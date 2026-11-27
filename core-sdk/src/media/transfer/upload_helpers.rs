//! Helper structures, presign payload construction, sandbox finalization, cache row assembly,
//! and file metadata utilities supporting the 3-step media upload pipeline (`MIN-W52-03`, `ATT-06`).

use std::path::{Path, PathBuf};

use tokio::fs;
use uuid::Uuid;

use crate::storage::MediaCacheRow;
use crate::transport::{
    CompleteMediaResponse, CoreErrorCode, MediaUsageScope, PresignMediaUploadRequest,
    TransportError,
};

use super::compute_file_sha256_streaming;
use super::stream_io::{sanitize_cache_filename, stream_copy_to_part};
use super::validation::{
    assert_finalized_cache_path, build_contained_cache_path, resolve_usage_scope_and_expiry,
    validate_media_id,
};

pub(super) struct UploadJob {
    pub(super) usage_scope: MediaUsageScope,
    pub(super) conversation_id: Option<String>,
    pub(super) idempotency_key: String,
    pub(super) transfer_id_override: Option<String>,
    pub(super) source_path: PathBuf,
    pub(super) remove_source_after_copy: bool,
    pub(super) file_name: String,
    pub(super) media_kind: String,
    pub(super) width: Option<u32>,
    pub(super) height: Option<u32>,
    pub(super) thumbnail_path: Option<PathBuf>,
    pub(super) now_ms: i64,
}

pub(super) async fn build_presign_request(
    job: &UploadJob,
) -> Result<(PresignMediaUploadRequest, String, u64, Option<u64>), TransportError> {
    let (sha256_hex, size_bytes) = compute_file_sha256_streaming(&job.source_path).await?;
    let (thumb_sha, thumb_size) = match job.thumbnail_path.as_deref() {
        Some(tp) if tp.exists() => {
            let (h, sz) = compute_file_sha256_streaming(tp).await?;
            (Some(h), Some(sz))
        }
        _ => (None, None),
    };
    let req = PresignMediaUploadRequest {
        usage_scope: job.usage_scope,
        conversation_id: job.conversation_id.clone(),
        file_name: job.file_name.clone(),
        declared_size_bytes: size_bytes,
        media_kind: job.media_kind.clone(),
        sha256_hex: sha256_hex.clone(),
        width: job.width,
        height: job.height,
        has_thumbnail: thumb_sha.is_some(),
        thumbnail_size_bytes: thumb_size,
        thumbnail_sha256_hex: thumb_sha,
    };
    Ok((req, sha256_hex, size_bytes, thumb_size))
}

pub(super) fn build_uploaded_cache_row(
    job: &UploadJob,
    sha256_hex: &str,
    completed: &CompleteMediaResponse,
    sandbox_str: &str,
) -> MediaCacheRow {
    let eff_conv = (job.usage_scope == MediaUsageScope::Message)
        .then(|| job.conversation_id.as_deref().unwrap_or(""));
    let (usage_scope, expires_at_ms) =
        resolve_usage_scope_and_expiry(completed.expires_at.as_deref(), eff_conv, job.now_ms);
    MediaCacheRow {
        media_id: completed.media_id.clone(),
        conversation_id: job.conversation_id.clone(),
        file_name: job.file_name.clone(),
        mime_type: completed.detected_mime.clone(),
        size_bytes: i64::try_from(completed.actual_size_bytes).unwrap_or(i64::MAX),
        width: job.width.map(i64::from),
        height: job.height.map(i64::from),
        local_path: Some(sandbox_str.to_owned()),
        thumbnail_path: job
            .thumbnail_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        download_status: "READY".to_owned(),
        last_accessed_at_ms: job.now_ms,
        media_kind: job.media_kind.to_ascii_uppercase(),
        usage_scope,
        origin_kind: "UPLOADED".to_owned(),
        expires_at_ms,
        sha256_hex: Some(sha256_hex.to_owned()),
        is_encrypted: false,
        pinned: false,
    }
}

pub(super) async fn finalize_sandbox_upload(
    job: &UploadJob,
    cache_dir: &Path,
    media_id: &str,
) -> Result<PathBuf, TransportError> {
    validate_media_id(media_id)?;
    fs::create_dir_all(cache_dir)
        .await
        .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("mkdir cache: {e}")))?;
    let safe = sanitize_cache_filename(&job.file_name);
    let final_path = build_contained_cache_path(cache_dir, &format!("{media_id}_file_{safe}"))?;
    let already_final = matches!(
        (std::fs::canonicalize(&job.source_path), std::fs::canonicalize(&final_path)),
        (Ok(ca), Ok(cb)) if ca == cb
    );
    if !already_final {
        let part = build_contained_cache_path(
            cache_dir,
            &format!("{media_id}_copy_{}.part", Uuid::now_v7()),
        )?;
        if let Err(e) = stream_copy_to_part(&job.source_path, &part).await {
            let _ = fs::remove_file(&part).await;
            return Err(e);
        }
        fs::rename(&part, &final_path)
            .await
            .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("finalize: {e}")))?;
        assert_finalized_cache_path(cache_dir, &final_path)?;
    }
    if job.remove_source_after_copy && final_path != job.source_path {
        let _ = fs::remove_file(&job.source_path).await;
    }
    Ok(final_path)
}

pub(super) async fn validate_file_size_limit(path: &Path, max: u64) -> Result<(), TransportError> {
    let len = fs::metadata(path)
        .await
        .map_err(|e| TransportError::new(CoreErrorCode::InvalidInput, format!("stat file: {e}")))?
        .len();
    if len == 0 {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "cannot upload empty file",
        ));
    }
    if len > max {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!("exceeds {max} B"),
        ));
    }
    Ok(())
}

pub(super) fn extract_file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment.bin")
        .to_owned()
}

pub(super) fn replace_extension(file_name: &str, new_ext: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("image");
    format!("{stem}.{new_ext}")
}

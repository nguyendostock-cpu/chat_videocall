//! Presign payload construction, sandbox finalization, cache row assembly, and file metadata
//! utilities supporting plaintext and `CME1` E2EE media uploads.

use std::path::{Path, PathBuf};

use tokio::fs;
use uuid::Uuid;

use crate::media::e2ee_stream::EncryptedStreamResult;
use crate::storage::MediaCacheRow;
use crate::transport::{
    CompleteMediaResponse, CoreErrorCode, MediaUsageScope, PresignMediaUploadRequest,
    TransportError,
};

use super::compute_file_sha256_streaming;
use super::stream_io::{sanitize_cache_filename, stream_copy_to_part};
use super::upload_types::{
    StageOutboundMediaParams, StagedMediaArtifact, UploadJob, UploadStagedE2eeMediaParams,
    UploadedE2eeMediaResult, UploadedMediaResult,
};
use super::validation::{
    assert_finalized_cache_path, build_contained_cache_path, resolve_usage_scope_and_expiry,
    validate_media_id,
};

pub(super) fn build_staged_temp_cache_row(
    params: &StageOutboundMediaParams,
    art: &StagedMediaArtifact,
) -> MediaCacheRow {
    MediaCacheRow {
        media_id: params.client_msg_id.clone(),
        conversation_id: Some(params.conversation_id.clone()),
        file_name: art.file_name.clone(),
        mime_type: art.mime_type.clone(),
        size_bytes: i64::try_from(art.size_bytes).unwrap_or(i64::MAX),
        width: art.width.map(i64::from),
        height: art.height.map(i64::from),
        local_path: Some(art.staged_path.to_string_lossy().into_owned()),
        thumbnail_path: art
            .thumbnail_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        download_status: "READY".to_owned(),
        last_accessed_at_ms: params.now_ms,
        media_kind: art.media_kind.clone(),
        usage_scope: "MESSAGE".to_owned(),
        origin_kind: "STAGED_OUTBOX".to_owned(),
        expires_at_ms: None,
        sha256_hex: Some(art.sha256_hex.clone()),
        is_encrypted: false,
        pinned: true,
    }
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
        is_encrypted: false,
    };
    Ok((req, sha256_hex, size_bytes, thumb_size))
}

pub(super) fn build_e2ee_presign_request(
    params: &UploadStagedE2eeMediaParams,
    main_enc: &EncryptedStreamResult,
    thumb_enc: Option<&EncryptedStreamResult>,
) -> PresignMediaUploadRequest {
    PresignMediaUploadRequest {
        usage_scope: MediaUsageScope::Message,
        conversation_id: Some(params.conversation_id.clone()),
        file_name: "encrypted.bin".to_owned(),
        declared_size_bytes: main_enc.ciphertext_bytes,
        media_kind: params.media_kind.clone(),
        sha256_hex: main_enc.ciphertext_sha256.clone(),
        width: None,
        height: None,
        has_thumbnail: thumb_enc.is_some(),
        thumbnail_size_bytes: thumb_enc.map(|t| t.ciphertext_bytes),
        thumbnail_sha256_hex: thumb_enc.map(|t| t.ciphertext_sha256.clone()),
        is_encrypted: true,
    }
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

pub(super) fn build_e2ee_uploaded_cache_row(
    params: &UploadStagedE2eeMediaParams,
    main_enc: &EncryptedStreamResult,
    completed: &CompleteMediaResponse,
    sandbox_str: &str,
) -> MediaCacheRow {
    let (usage_scope, expires_at_ms) = resolve_usage_scope_and_expiry(
        completed.expires_at.as_deref(),
        Some(&params.conversation_id),
        params.now_ms,
    );
    MediaCacheRow {
        media_id: completed.media_id.clone(),
        conversation_id: Some(params.conversation_id.clone()),
        file_name: params.file_name.clone(),
        mime_type: params.mime_type.clone(),
        size_bytes: i64::try_from(main_enc.plaintext_bytes).unwrap_or(i64::MAX),
        width: params.width.map(i64::from),
        height: params.height.map(i64::from),
        local_path: Some(sandbox_str.to_owned()),
        thumbnail_path: params
            .thumbnail_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        download_status: "READY".to_owned(),
        last_accessed_at_ms: params.now_ms,
        media_kind: params.media_kind.to_ascii_uppercase(),
        usage_scope,
        origin_kind: "UPLOADED".to_owned(),
        expires_at_ms,
        sha256_hex: Some(main_enc.plaintext_sha256.clone()),
        is_encrypted: true,
        pinned: false,
    }
}

pub(super) fn build_e2ee_uploaded_result(
    params: &UploadStagedE2eeMediaParams,
    main_enc: &EncryptedStreamResult,
    thumb_enc: Option<&EncryptedStreamResult>,
    media_id: String,
    sandbox: PathBuf,
) -> UploadedE2eeMediaResult {
    UploadedE2eeMediaResult {
        uploaded: UploadedMediaResult {
            media_id,
            detected_mime: params.mime_type.clone(),
            actual_size_bytes: main_enc.plaintext_bytes,
            width: params.width,
            height: params.height,
            sha256_hex: main_enc.plaintext_sha256.clone(),
            local_path: sandbox,
            thumbnail_path: params.thumbnail_path.clone(),
        },
        plaintext_size_bytes: main_enc.plaintext_bytes,
        plaintext_sha256: main_enc.plaintext_sha256.clone(),
        ciphertext_sha256: main_enc.ciphertext_sha256.clone(),
        thumb_plaintext_sha256: thumb_enc.map(|e| e.plaintext_sha256.clone()),
        thumb_ciphertext_sha256: thumb_enc.map(|e| e.ciphertext_sha256.clone()),
    }
}

pub(super) async fn finalize_sandbox_copy(
    source_path: &Path,
    file_name: &str,
    remove_source_after_copy: bool,
    cache_dir: &Path,
    media_id: &str,
) -> Result<PathBuf, TransportError> {
    validate_media_id(media_id)?;
    fs::create_dir_all(cache_dir)
        .await
        .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("mkdir cache: {e}")))?;
    let safe = sanitize_cache_filename(file_name);
    let final_path = build_contained_cache_path(cache_dir, &format!("{media_id}_file_{safe}"))?;
    let already_final = matches!(
        (std::fs::canonicalize(source_path), std::fs::canonicalize(&final_path)),
        (Ok(ca), Ok(cb)) if ca == cb
    );
    if !already_final {
        let part = build_contained_cache_path(
            cache_dir,
            &format!("{media_id}_copy_{}.part", Uuid::now_v7()),
        )?;
        if let Err(e) = stream_copy_to_part(source_path, &part).await {
            let _ = fs::remove_file(&part).await;
            return Err(e);
        }
        fs::rename(&part, &final_path)
            .await
            .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("finalize: {e}")))?;
        assert_finalized_cache_path(cache_dir, &final_path)?;
    }
    if remove_source_after_copy && final_path != source_path {
        let _ = fs::remove_file(source_path).await;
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

pub(super) fn infer_non_image_kind_and_mime(path: &Path) -> (&'static str, &'static str) {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp4") => ("VIDEO", "video/mp4"),
        Some("mov") => ("VIDEO", "video/quicktime"),
        Some("webm") => ("VIDEO", "video/webm"),
        Some("mkv") => ("VIDEO", "video/x-matroska"),
        Some("mp3") => ("AUDIO", "audio/mpeg"),
        Some("ogg" | "opus") => ("AUDIO", "audio/ogg"),
        Some("wav") => ("AUDIO", "audio/wav"),
        Some("m4a") => ("AUDIO", "audio/mp4"),
        Some("pdf") => ("FILE", "application/pdf"),
        _ => ("FILE", "application/octet-stream"),
    }
}

//! 3-step HTTP/2 disk-streaming media upload pipeline (`presign-upload` -> PUT -> `/complete`),
//! `Avatar` guard + EXIF strip, and `thumbnail_sha256_hex` (`ATT-04`, `ATT-06`, `ATT-11`, Wave 5.2).

use std::path::{Path, PathBuf};

use tokio::fs;
use uuid::Uuid;

use crate::media::exif_sanitize::sanitize_image_file_async;
use crate::media::image_guard::{
    ImageGuardScope, ImageTransferDirection, MAX_AVATAR_FILE_BYTES, MAX_MEDIA_FILE_BYTES,
    generate_safe_thumbnail_async, is_gif_file, is_raster_image_extension,
    validate_image_dimensions_async,
};
use crate::storage::MediaCacheRow;
use crate::transport::{
    CompleteMediaResponse, CoreErrorCode, MediaTransferState, MediaUsageScope,
    PresignMediaUploadRequest, PresignMediaUploadResponse, TransportError,
};

use super::stream_io::{sanitize_cache_filename, stream_copy_to_part, stream_put_file};
use super::validation::{
    assert_finalized_cache_path, build_contained_cache_path, resolve_usage_scope_and_expiry,
    validate_media_id,
};
use super::{
    MediaTransferService, UploadMediaParams, UploadStagedMediaParams, UploadedMediaResult,
    compute_file_sha256_streaming,
};

struct UploadJob {
    usage_scope: MediaUsageScope,
    conversation_id: Option<String>,
    idempotency_key: String,
    transfer_id_override: Option<String>,
    source_path: PathBuf,
    remove_source_after_copy: bool,
    file_name: String,
    media_kind: String,
    width: Option<u32>,
    height: Option<u32>,
    thumbnail_path: Option<PathBuf>,
    now_ms: i64,
}

impl MediaTransferService {
    /// Uploads a staged `SEND_MEDIA` file using deterministic `client_msg_id` as `Idempotency-Key`
    /// and `transfer_id` (progress & cancel registry key).
    pub async fn upload_staged_media(
        &self,
        params: UploadStagedMediaParams,
    ) -> Result<UploadedMediaResult, TransportError> {
        validate_media_id(&params.client_msg_id)?;
        let job = UploadJob {
            usage_scope: MediaUsageScope::Message,
            conversation_id: Some(params.conversation_id),
            idempotency_key: params.client_msg_id.clone(),
            transfer_id_override: Some(params.client_msg_id),
            source_path: params.staged_file_path,
            remove_source_after_copy: true,
            file_name: params.file_name,
            media_kind: params.media_kind,
            width: params.width,
            height: params.height,
            thumbnail_path: params.thumbnail_path,
            now_ms: params.now_ms,
        };
        self.run_presign_put_complete(job).await
    }

    /// Executes the direct 3-step upload pipeline, enforcing `ImageGuardScope::Avatar` + EXIF
    /// sanitization for avatars and copying into `cache_dir`.
    pub async fn upload_media_file(
        &self,
        params: UploadMediaParams,
    ) -> Result<UploadedMediaResult, TransportError> {
        let (job, temp_sanitized) = self.prepare_direct_job(&params).await?;
        let res = self.run_presign_put_complete(job).await;
        if let Some(tmp) = temp_sanitized {
            let _ = fs::remove_file(tmp).await;
        }
        res
    }

    async fn run_presign_put_complete(
        &self,
        job: UploadJob,
    ) -> Result<UploadedMediaResult, TransportError> {
        let (req, sha256_hex, size_bytes, thumb_size) = build_presign_request(&job).await?;
        let presign = self
            .http
            .presign_media_upload(&req, &job.idempotency_key)
            .await?;
        validate_media_id(&presign.media_id)?;

        let transfer_id = job
            .transfer_id_override
            .as_deref()
            .unwrap_or(&presign.media_id);
        let thumb = job.thumbnail_path.as_deref().zip(thumb_size);
        self.upload_presigned_objects(transfer_id, &job.source_path, size_bytes, thumb, &presign)
            .await?;

        let completed = self.http.complete_media_upload(&presign.media_id).await?;
        validate_media_id(&completed.media_id)?;
        let sandbox_path =
            finalize_sandbox_upload(&job, &self.cache_dir, &completed.media_id).await?;
        let sandbox_str = sandbox_path.to_string_lossy().into_owned();
        self.record_uploaded_cache(&job, &sha256_hex, &completed, &sandbox_str)
            .await?;
        self.emit_progress(
            transfer_id,
            completed.actual_size_bytes,
            completed.actual_size_bytes,
            MediaTransferState::Completed,
            Some(sandbox_str),
        );
        Ok(UploadedMediaResult {
            media_id: completed.media_id,
            detected_mime: completed.detected_mime,
            actual_size_bytes: completed.actual_size_bytes,
            width: job.width,
            height: job.height,
            sha256_hex,
            local_path: sandbox_path,
            thumbnail_path: job.thumbnail_path,
        })
    }

    async fn prepare_direct_job(
        &self,
        params: &UploadMediaParams,
    ) -> Result<(UploadJob, Option<PathBuf>), TransportError> {
        let max_bytes = if params.usage_scope == MediaUsageScope::Avatar {
            MAX_AVATAR_FILE_BYTES
        } else {
            MAX_MEDIA_FILE_BYTES
        };
        validate_file_size_limit(&params.local_file_path, max_bytes).await?;
        let is_image = params.media_kind.eq_ignore_ascii_case("IMAGE")
            || is_raster_image_extension(&params.local_file_path)
            || is_gif_file(&params.local_file_path);

        let mut job = UploadJob {
            usage_scope: params.usage_scope,
            conversation_id: params.conversation_id.clone(),
            idempotency_key: Uuid::now_v7().to_string(),
            transfer_id_override: None,
            source_path: params.local_file_path.clone(),
            remove_source_after_copy: false,
            file_name: extract_file_name(&params.local_file_path),
            media_kind: params.media_kind.clone(),
            width: None,
            height: None,
            thumbnail_path: None,
            now_ms: params.now_ms,
        };
        let temp_san = if is_image {
            self.populate_direct_image_job(&mut job, params.generate_thumbnail)
                .await?
        } else {
            None
        };
        Ok((job, temp_san))
    }

    async fn populate_direct_image_job(
        &self,
        job: &mut UploadJob,
        generate_thumbnail: bool,
    ) -> Result<Option<PathBuf>, TransportError> {
        let (temp_san, is_gif) = if job.usage_scope == MediaUsageScope::Avatar {
            self.ensure_cache_dir().await?;
            let tmp = self
                .cache_dir
                .join(format!("avatar_{}.bin", Uuid::now_v7()));
            let san = sanitize_image_file_async(
                job.source_path.clone(),
                tmp.clone(),
                ImageGuardScope::Avatar,
                false,
            )
            .await?;
            job.source_path.clone_from(&tmp);
            job.file_name = replace_extension(&job.file_name, &san.extension);
            job.width = Some(san.width);
            job.height = Some(san.height);
            (Some(tmp), san.is_gif)
        } else {
            let dims = validate_image_dimensions_async(
                job.source_path.clone(),
                ImageGuardScope::MainImage,
                ImageTransferDirection::Upload,
            )
            .await?;
            job.width = Some(dims.width);
            job.height = Some(dims.height);
            (None, is_gif_file(&job.source_path))
        };
        if generate_thumbnail && !is_gif {
            self.ensure_cache_dir().await?;
            let tp = self.cache_dir.join(format!("thumb_{}.jpg", Uuid::now_v7()));
            job.thumbnail_path = Some(
                generate_safe_thumbnail_async(job.source_path.clone(), tp, 512)
                    .await?
                    .path,
            );
        }
        Ok(temp_san)
    }

    async fn upload_presigned_objects(
        &self,
        transfer_id: &str,
        main_path: &Path,
        main_size: u64,
        thumb: Option<(&Path, u64)>,
        presign: &PresignMediaUploadResponse,
    ) -> Result<(), TransportError> {
        let (cancel_rx, _cancel_guard) = self.cancel_registry.register(transfer_id);
        let put_main = stream_put_file(
            self,
            transfer_id,
            &presign.upload_url,
            &presign.required_headers,
            main_path,
            main_size,
            cancel_rx.clone(),
        );
        if let Err(e) = put_main.await {
            self.emit_progress(transfer_id, 0, main_size, MediaTransferState::Failed, None);
            return Err(e);
        }
        if let (Some((tp, t_sz)), Some(t_url)) = (thumb, presign.thumbnail_upload_url.as_deref()) {
            let hdrs = &presign.thumbnail_required_headers;
            stream_put_file(self, transfer_id, t_url, hdrs, tp, t_sz, cancel_rx).await?;
        }
        Ok(())
    }

    async fn record_uploaded_cache(
        &self,
        job: &UploadJob,
        sha256_hex: &str,
        completed: &CompleteMediaResponse,
        sandbox_str: &str,
    ) -> Result<(), TransportError> {
        let eff_conv = (job.usage_scope == MediaUsageScope::Message)
            .then(|| job.conversation_id.as_deref().unwrap_or(""));
        let (usage_scope, expires_at_ms) =
            resolve_usage_scope_and_expiry(completed.expires_at.as_deref(), eff_conv, job.now_ms);
        let thumbnail_path = job
            .thumbnail_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        self.storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: completed.media_id.clone(),
                conversation_id: job.conversation_id.clone(),
                file_name: job.file_name.clone(),
                mime_type: completed.detected_mime.clone(),
                size_bytes: i64::try_from(completed.actual_size_bytes).unwrap_or(i64::MAX),
                width: job.width.map(i64::from),
                height: job.height.map(i64::from),
                local_path: Some(sandbox_str.to_owned()),
                thumbnail_path,
                download_status: "READY".to_owned(),
                last_accessed_at_ms: job.now_ms,
                media_kind: job.media_kind.to_ascii_uppercase(),
                usage_scope,
                origin_kind: "UPLOADED".to_owned(),
                expires_at_ms,
                sha256_hex: Some(sha256_hex.to_owned()),
                is_encrypted: false,
                pinned: false,
            })
            .await?;
        Ok(())
    }
}

async fn build_presign_request(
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

async fn finalize_sandbox_upload(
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
        let part_name = format!("{media_id}_copy_{}.part", Uuid::now_v7());
        let part = build_contained_cache_path(cache_dir, &part_name)?;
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

pub(super) async fn validate_file_size_limit(
    path: &Path,
    max_allowed: u64,
) -> Result<(), TransportError> {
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
    if len > max_allowed {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!("exceeds {max_allowed} B"),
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

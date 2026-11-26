//! 3-step HTTP/2 disk-streaming media upload pipeline (`presign-upload` -> PUT -> `/complete`)
//! with sandbox file copying (`ATT-06`), same-origin Bearer guard (`ATT-04`), and `v3` metadata.

use std::path::{Path, PathBuf};

use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use uuid::Uuid;

use crate::media::image_guard::{
    GeneratedThumbnail, ImageGuardScope, ImageTransferDirection, MAX_AVATAR_FILE_BYTES,
    MAX_MEDIA_FILE_BYTES, generate_safe_thumbnail_async, is_raster_image_extension,
    validate_image_dimensions_async,
};
use crate::storage::MediaCacheRow;
use crate::transport::{
    CompleteMediaResponse, CoreErrorCode, MediaTransferState, MediaUsageScope,
    PresignMediaUploadRequest, PresignMediaUploadResponse, TransportError,
};

use super::stream_io::{sanitize_cache_filename, stream_put_file};
use super::validation::{
    assert_finalized_cache_path, build_contained_cache_path, resolve_usage_scope_and_expiry,
    validate_media_id,
};
use super::{
    MediaTransferService, STREAM_CHUNK_BYTES, UploadMediaParams, UploadedMediaResult,
    compute_file_sha256_streaming,
};

struct PreparedUploadArtifact {
    file_name: String,
    sha256_hex: String,
    size_bytes: u64,
    width: Option<u32>,
    height: Option<u32>,
    thumbnail: Option<GeneratedThumbnail>,
}

impl MediaTransferService {
    /// Executes the 3-step media upload pipeline (`presign-upload` -> `<= 64 KiB` disk stream PUT
    /// -> `/complete`), running Upload-side Image Bomb Guard (`<= 8192x8192`) before decode and
    /// copying the source file into `self.cache_dir` before persisting `media_cache.local_path`.
    pub async fn upload_media_file(
        &self,
        params: UploadMediaParams,
    ) -> Result<UploadedMediaResult, TransportError> {
        let prepared = self.prepare_upload_artifact(&params).await?;
        let presign = self.request_upload_presign(&params, &prepared).await?;
        validate_media_id(&presign.media_id)?;

        self.upload_presigned_objects(&params, &prepared, &presign)
            .await?;

        let completed = self.http.complete_media_upload(&presign.media_id).await?;
        validate_media_id(&completed.media_id)?;
        let sandbox_path = copy_file_into_sandbox(
            &params.local_file_path,
            &self.cache_dir,
            &completed.media_id,
            &prepared.file_name,
        )
        .await?;
        let sandbox_path_str = sandbox_path.to_string_lossy().into_owned();

        self.record_uploaded_cache(&params, &prepared, &completed, &sandbox_path_str)
            .await?;

        self.emit_progress(
            &completed.media_id,
            completed.actual_size_bytes,
            completed.actual_size_bytes,
            MediaTransferState::Completed,
            Some(sandbox_path_str),
        );

        Ok(UploadedMediaResult {
            media_id: completed.media_id,
            detected_mime: completed.detected_mime,
            actual_size_bytes: completed.actual_size_bytes,
            width: prepared.width,
            height: prepared.height,
            sha256_hex: prepared.sha256_hex,
            local_path: sandbox_path,
            thumbnail_path: prepared.thumbnail.map(|t| t.path),
        })
    }

    async fn request_upload_presign(
        &self,
        params: &UploadMediaParams,
        prepared: &PreparedUploadArtifact,
    ) -> Result<PresignMediaUploadResponse, TransportError> {
        let idempotency_key = Uuid::now_v7().to_string();
        let req = PresignMediaUploadRequest {
            usage_scope: params.usage_scope,
            conversation_id: params.conversation_id.clone(),
            file_name: prepared.file_name.clone(),
            declared_size_bytes: prepared.size_bytes,
            media_kind: params.media_kind.clone(),
            sha256_hex: prepared.sha256_hex.clone(),
            width: prepared.width,
            height: prepared.height,
            has_thumbnail: prepared.thumbnail.is_some(),
            thumbnail_size_bytes: prepared.thumbnail.as_ref().map(|t| t.size_bytes),
        };
        self.http.presign_media_upload(&req, &idempotency_key).await
    }

    async fn upload_presigned_objects(
        &self,
        params: &UploadMediaParams,
        prepared: &PreparedUploadArtifact,
        presign: &PresignMediaUploadResponse,
    ) -> Result<(), TransportError> {
        let (cancel_rx, _cancel_guard) = self.cancel_registry.register(&presign.media_id);
        if let Err(err) = stream_put_file(
            self,
            &presign.media_id,
            &presign.upload_url,
            &presign.required_headers,
            &params.local_file_path,
            prepared.size_bytes,
            cancel_rx.clone(),
        )
        .await
        {
            self.emit_progress(
                &presign.media_id,
                0,
                prepared.size_bytes,
                MediaTransferState::Failed,
                None,
            );
            return Err(err);
        }

        if let (Some(thumb), Some(thumb_url)) = (
            prepared.thumbnail.as_ref(),
            presign.thumbnail_upload_url.as_deref(),
        ) {
            stream_put_file(
                self,
                &presign.media_id,
                thumb_url,
                &presign.thumbnail_required_headers,
                &thumb.path,
                thumb.size_bytes,
                cancel_rx,
            )
            .await?;
        }
        Ok(())
    }

    async fn record_uploaded_cache(
        &self,
        params: &UploadMediaParams,
        prepared: &PreparedUploadArtifact,
        completed: &CompleteMediaResponse,
        sandbox_path_str: &str,
    ) -> Result<(), TransportError> {
        let effective_conv = match params.usage_scope {
            MediaUsageScope::Message => params.conversation_id.as_deref().or(Some("")),
            MediaUsageScope::Avatar => None,
        };
        let (usage_scope, expires_at_ms) = resolve_usage_scope_and_expiry(
            completed.expires_at.as_deref(),
            effective_conv,
            params.now_ms,
        );
        self.storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: completed.media_id.clone(),
                conversation_id: params.conversation_id.clone(),
                file_name: prepared.file_name.clone(),
                mime_type: completed.detected_mime.clone(),
                size_bytes: i64::try_from(completed.actual_size_bytes).unwrap_or(i64::MAX),
                width: prepared.width.map(i64::from),
                height: prepared.height.map(i64::from),
                local_path: Some(sandbox_path_str.to_owned()),
                thumbnail_path: prepared
                    .thumbnail
                    .as_ref()
                    .map(|t| t.path.to_string_lossy().into_owned()),
                download_status: "READY".to_owned(),
                last_accessed_at_ms: params.now_ms,
                media_kind: params.media_kind.to_ascii_uppercase(),
                usage_scope,
                origin_kind: "UPLOADED".to_owned(),
                expires_at_ms,
                sha256_hex: Some(prepared.sha256_hex.clone()),
                is_encrypted: false,
                pinned: false,
            })
            .await?;
        Ok(())
    }

    async fn prepare_upload_artifact(
        &self,
        params: &UploadMediaParams,
    ) -> Result<PreparedUploadArtifact, TransportError> {
        validate_upload_file_size(params).await?;

        let is_image = params.media_kind.eq_ignore_ascii_case("IMAGE")
            || is_raster_image_extension(&params.local_file_path);
        let (width, height, thumbnail) = if is_image {
            self.inspect_and_thumbnail_upload(params).await?
        } else {
            (None, None, None)
        };

        let (sha256_hex, size_bytes) =
            compute_file_sha256_streaming(&params.local_file_path).await?;
        let file_name = params
            .local_file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("attachment.bin")
            .to_owned();

        Ok(PreparedUploadArtifact {
            file_name,
            sha256_hex,
            size_bytes,
            width,
            height,
            thumbnail,
        })
    }

    async fn inspect_and_thumbnail_upload(
        &self,
        params: &UploadMediaParams,
    ) -> Result<(Option<u32>, Option<u32>, Option<GeneratedThumbnail>), TransportError> {
        let dims = validate_image_dimensions_async(
            params.local_file_path.clone(),
            ImageGuardScope::MainImage,
            ImageTransferDirection::Upload,
        )
        .await?;

        let thumbnail = if params.generate_thumbnail {
            fs::create_dir_all(&self.cache_dir).await.map_err(|err| {
                TransportError::new(
                    CoreErrorCode::Internal,
                    format!("failed to create media cache dir: {err}"),
                )
            })?;
            let thumb_path = self.cache_dir.join(format!("thumb_{}.jpg", Uuid::now_v7()));
            Some(
                generate_safe_thumbnail_async(params.local_file_path.clone(), thumb_path, 512)
                    .await?,
            )
        } else {
            None
        };

        Ok((Some(dims.width), Some(dims.height), thumbnail))
    }
}

async fn validate_upload_file_size(params: &UploadMediaParams) -> Result<(), TransportError> {
    let meta = fs::metadata(&params.local_file_path).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("cannot stat upload file: {err}"),
        )
    })?;
    let max_allowed = match params.usage_scope {
        MediaUsageScope::Message => MAX_MEDIA_FILE_BYTES,
        MediaUsageScope::Avatar => MAX_AVATAR_FILE_BYTES,
    };
    if meta.len() == 0 {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "cannot upload empty file",
        ));
    }
    if meta.len() > max_allowed {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!(
                "upload file ({} bytes) exceeds limit {} bytes",
                meta.len(),
                max_allowed
            ),
        ));
    }
    Ok(())
}

async fn copy_file_into_sandbox(
    src_path: &Path,
    cache_dir: &Path,
    media_id: &str,
    file_name: &str,
) -> Result<PathBuf, TransportError> {
    validate_media_id(media_id)?;
    fs::create_dir_all(cache_dir).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::Internal,
            format!("failed to create media cache dir: {err}"),
        )
    })?;
    let final_name = format!("{media_id}_file_{}", sanitize_cache_filename(file_name));
    let final_path = build_contained_cache_path(cache_dir, &final_name)?;
    if let (Ok(c_src), Ok(c_dst)) = (
        std::fs::canonicalize(src_path),
        std::fs::canonicalize(&final_path),
    ) && c_src == c_dst
    {
        return Ok(final_path);
    }
    let part_name = format!("{media_id}_copy_{}.part", Uuid::now_v7());
    let part_path = build_contained_cache_path(cache_dir, &part_name)?;
    if let Err(err) = stream_copy_to_part(src_path, &part_path).await {
        let _ = fs::remove_file(&part_path).await;
        return Err(err);
    }
    fs::rename(&part_path, &final_path).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::Internal,
            format!("failed to finalize sandboxed upload copy: {err}"),
        )
    })?;
    assert_finalized_cache_path(cache_dir, &final_path)?;
    Ok(final_path)
}

async fn stream_copy_to_part(src_path: &Path, part_path: &Path) -> Result<(), TransportError> {
    let mut src = File::open(src_path).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("failed to open source file for sandbox copy: {err}"),
        )
    })?;
    let mut dst = File::create(part_path).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::Internal,
            format!("failed to create sandbox staging copy: {err}"),
        )
    })?;
    let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
    loop {
        let n = src.read(&mut buf).await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to read source file during sandbox copy: {err}"),
            )
        })?;
        if n == 0 {
            break;
        }
        if let Some(chunk) = buf.get(..n) {
            dst.write_all(chunk).await.map_err(|err| {
                TransportError::new(
                    CoreErrorCode::Internal,
                    format!("failed to write sandbox copy chunk: {err}"),
                )
            })?;
        }
    }
    dst.flush().await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::Internal,
            format!("failed to flush sandbox copy: {err}"),
        )
    })?;
    Ok(())
}

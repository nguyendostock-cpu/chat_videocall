//! 3-step HTTP/2 disk-streaming media upload pipeline (`presign-upload` -> PUT -> `/complete`).

use std::collections::HashMap;
use std::path::Path;

use bytes::Bytes;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use tokio::fs::{self, File};
use tokio::io::AsyncReadExt as _;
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
    /// -> `/complete`), running the Upload-side Image Bomb Guard (`<= 8192x8192`) before decode.
    pub async fn upload_media_file(
        &self,
        params: UploadMediaParams,
    ) -> Result<UploadedMediaResult, TransportError> {
        let prepared = self.prepare_upload_artifact(&params).await?;
        let presign = self.request_upload_presign(&params, &prepared).await?;

        self.upload_presigned_objects(&params, &prepared, &presign)
            .await?;

        let completed = self.http.complete_media_upload(&presign.media_id).await?;
        let local_path_str = params.local_file_path.to_string_lossy().into_owned();
        if let Some(ref conv_id) = params.conversation_id {
            self.record_uploaded_cache(
                conv_id,
                &prepared,
                &completed,
                &local_path_str,
                params.now_ms,
            )
            .await?;
        }

        self.emit_progress(
            &completed.media_id,
            completed.actual_size_bytes,
            completed.actual_size_bytes,
            MediaTransferState::Completed,
            Some(local_path_str),
        );

        Ok(UploadedMediaResult {
            media_id: completed.media_id,
            detected_mime: completed.detected_mime,
            actual_size_bytes: completed.actual_size_bytes,
            width: prepared.width,
            height: prepared.height,
            sha256_hex: prepared.sha256_hex,
            local_path: params.local_file_path,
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
        if let Err(err) = self
            .stream_put_file(
                &presign.media_id,
                &presign.upload_url,
                &presign.required_headers,
                &params.local_file_path,
                prepared.size_bytes,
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
            self.stream_put_file(
                &presign.media_id,
                thumb_url,
                &presign.thumbnail_required_headers,
                &thumb.path,
                thumb.size_bytes,
            )
            .await?;
        }
        Ok(())
    }

    async fn record_uploaded_cache(
        &self,
        conv_id: &str,
        prepared: &PreparedUploadArtifact,
        completed: &CompleteMediaResponse,
        local_path_str: &str,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        self.storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: completed.media_id.clone(),
                conversation_id: conv_id.to_owned(),
                file_name: prepared.file_name.clone(),
                mime_type: completed.detected_mime.clone(),
                size_bytes: i64::try_from(completed.actual_size_bytes).unwrap_or(i64::MAX),
                width: prepared.width.map(i64::from),
                height: prepared.height.map(i64::from),
                local_path: Some(local_path_str.to_owned()),
                thumbnail_path: prepared
                    .thumbnail
                    .as_ref()
                    .map(|t| t.path.to_string_lossy().into_owned()),
                download_status: "READY".to_owned(),
                last_accessed_at_ms: now_ms,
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

    async fn stream_put_file(
        &self,
        media_id: &str,
        upload_url: &str,
        required_headers: &HashMap<String, String>,
        file_path: &Path,
        total_bytes: u64,
    ) -> Result<(), TransportError> {
        let headers = build_presigned_headers(required_headers)?;
        let file = File::open(file_path).await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("cannot open file for streaming PUT: {err}"),
            )
        })?;
        let stream = futures_util::stream::try_unfold(file, |mut f| async move {
            let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
            let n = f.read(&mut buf).await?;
            if n == 0 {
                Ok::<Option<(Bytes, File)>, std::io::Error>(None)
            } else {
                buf.truncate(n);
                Ok(Some((Bytes::from(buf), f)))
            }
        });

        self.emit_progress(
            media_id,
            0,
            total_bytes,
            MediaTransferState::InProgress,
            None,
        );
        let resp = self
            .stream_client
            .put(upload_url)
            .headers(headers)
            .header(reqwest::header::CONTENT_LENGTH, total_bytes)
            .body(reqwest::Body::wrap_stream(stream))
            .send()
            .await
            .map_err(|err| map_stream_transport_error(&err))?;

        if !resp.status().is_success() {
            return Err(TransportError::new(
                CoreErrorCode::from_http_status(resp.status().as_u16()),
                format!(
                    "presigned upload rejected with HTTP {}",
                    resp.status().as_u16()
                ),
            ));
        }

        self.emit_progress(
            media_id,
            total_bytes,
            total_bytes,
            MediaTransferState::InProgress,
            None,
        );
        Ok(())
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

fn build_presigned_headers(
    required_headers: &HashMap<String, String>,
) -> Result<HeaderMap, TransportError> {
    let mut headers = HeaderMap::new();
    for (k, v) in required_headers {
        let name = HeaderName::from_bytes(k.as_bytes()).map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("invalid presigned header name {k}: {err}"),
            )
        })?;
        let val = HeaderValue::from_str(v).map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("invalid presigned header value: {err}"),
            )
        })?;
        headers.insert(name, val);
    }
    Ok(headers)
}

fn map_stream_transport_error(err: &reqwest::Error) -> TransportError {
    let code = if err.is_timeout() || err.is_connect() {
        CoreErrorCode::ServiceUnavailable
    } else {
        CoreErrorCode::Internal
    };
    TransportError::new(code, format!("streaming media PUT failed: {err}"))
}

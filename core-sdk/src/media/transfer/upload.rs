//! 3-step HTTP/2 disk-streaming media upload pipeline (`presign-upload` -> PUT -> `/complete`),
//! `CME1` streaming E2EE staged uploads, `Avatar` guard + EXIF strip, and `thumbnail_sha256_hex`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tokio::fs;
use tokio::sync::watch;
use uuid::Uuid;

use crate::media::e2ee_stream::{EncryptedStreamResult, encrypt_file_streaming_async};
use crate::media::exif_sanitize::sanitize_image_file_async;
use crate::media::image_guard::{
    ImageGuardScope, ImageTransferDirection, MAX_AVATAR_FILE_BYTES, MAX_MEDIA_FILE_BYTES,
    MAX_THUMBNAIL_BYTES, generate_safe_thumbnail_async, is_gif_file, is_raster_image_extension,
    validate_image_dimensions_async,
};
use crate::transport::{
    CoreErrorCode, MediaTransferState, MediaUsageScope, PresignMediaUploadResponse, TransportError,
};

use super::stream_io::stream_put_file;
use super::upload_helpers::{
    UploadJob, build_e2ee_presign_request, build_e2ee_uploaded_cache_row, build_presign_request,
    build_uploaded_cache_row, extract_file_name, finalize_sandbox_copy, replace_extension,
    validate_file_size_limit,
};
use super::validation::{build_contained_cache_path, validate_media_id};
use super::{
    MediaTransferService, UploadMediaParams, UploadStagedE2eeMediaParams, UploadStagedMediaParams,
    UploadedE2eeMediaResult, UploadedMediaResult,
};

impl MediaTransferService {
    /// Uploads a staged plaintext `SEND_MEDIA` file using `client_msg_id` as `Idempotency-Key`.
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
            remove_source_after_copy: false,
            file_name: params.file_name,
            media_kind: params.media_kind,
            width: params.width,
            height: params.height,
            thumbnail_path: params.thumbnail_path,
            now_ms: params.now_ms,
        };
        self.run_presign_put_complete(job).await
    }

    /// Encrypts a staged `SEND_MEDIA` file (and optional thumbnail) with `CME1` into temp `.enc`
    /// files in `cache_dir`, uploads ciphertext with `is_encrypted: true`, caches the **plaintext**
    /// file with `is_encrypted: true`, and removes temp `.enc` files on every exit path.
    pub async fn upload_staged_e2ee_media(
        &self,
        params: UploadStagedE2eeMediaParams,
    ) -> Result<UploadedE2eeMediaResult, TransportError> {
        validate_media_id(&params.client_msg_id)?;
        self.ensure_cache_dir().await?;
        let nonce = Uuid::now_v7();
        let enc_main = build_contained_cache_path(
            &self.cache_dir,
            &format!("{}_enc_{nonce}.enc", params.client_msg_id),
        )?;
        let main_enc = encrypt_file_streaming_async(
            params.staged_file_path.clone(),
            enc_main.clone(),
            params.file_key,
            params.nonce_prefix,
            MAX_MEDIA_FILE_BYTES,
        )
        .await?;

        let (enc_thumb, thumb_enc) = match self.encrypt_staged_thumbnail(&params, nonce).await {
            Ok(pair) => pair,
            Err(err) => {
                let _ = fs::remove_file(&enc_main).await;
                return Err(err);
            }
        };
        let result = self
            .run_e2ee_presign_put_complete(
                &params,
                &enc_main,
                &main_enc,
                enc_thumb.as_deref().zip(thumb_enc.as_ref()),
            )
            .await;
        let _ = fs::remove_file(&enc_main).await;
        if let Some(tp) = enc_thumb {
            let _ = fs::remove_file(tp).await;
        }
        result
    }

    /// Direct 3-step upload enforcing `ImageGuardScope::Avatar` + EXIF strip and sandbox copy.
    pub async fn upload_media_file(
        &self,
        params: UploadMediaParams,
    ) -> Result<UploadedMediaResult, TransportError> {
        let (job, temp_sanitized) = self.prepare_direct_job(&params).await?;
        let generated_thumb = job.thumbnail_path.clone();
        let res = self.run_presign_put_complete(job).await;
        if let Some(tmp) = temp_sanitized {
            let _ = fs::remove_file(tmp).await;
        }
        if res.is_err()
            && let Some(tp) = generated_thumb
        {
            let _ = fs::remove_file(tp).await;
        }
        res
    }

    async fn encrypt_staged_thumbnail(
        &self,
        params: &UploadStagedE2eeMediaParams,
        nonce: Uuid,
    ) -> Result<(Option<PathBuf>, Option<EncryptedStreamResult>), TransportError> {
        let Some(ref thumb_src) = params.thumbnail_path else {
            return Ok((None, None));
        };
        if !thumb_src.exists() {
            return Ok((None, None));
        }
        let (Some(tk), Some(tn)) = (params.thumb_key, params.thumb_nonce_prefix) else {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "missing e2ee thumbnail key",
            ));
        };
        let enc_thumb = build_contained_cache_path(
            &self.cache_dir,
            &format!("{}_thumb_enc_{nonce}.enc", params.client_msg_id),
        )?;
        let enc = encrypt_file_streaming_async(
            thumb_src.clone(),
            enc_thumb.clone(),
            tk,
            tn,
            MAX_THUMBNAIL_BYTES,
        )
        .await?;
        Ok((Some(enc_thumb), Some(enc)))
    }

    async fn run_e2ee_presign_put_complete(
        &self,
        params: &UploadStagedE2eeMediaParams,
        enc_main: &Path,
        main_enc: &EncryptedStreamResult,
        enc_thumb: Option<(&Path, &EncryptedStreamResult)>,
    ) -> Result<UploadedE2eeMediaResult, TransportError> {
        let req = build_e2ee_presign_request(params, main_enc, enc_thumb.map(|(_, e)| e));
        let presign = self
            .http
            .presign_media_upload(&req, &params.client_msg_id)
            .await?;
        validate_media_id(&presign.media_id)?;
        let thumb_put = enc_thumb.map(|(p, e)| (p, e.ciphertext_bytes));
        self.upload_presigned_objects(
            &params.client_msg_id,
            enc_main,
            main_enc.ciphertext_bytes,
            thumb_put,
            &presign,
        )
        .await?;

        let completed = self.http.complete_media_upload(&presign.media_id).await?;
        validate_media_id(&completed.media_id)?;
        let sandbox = finalize_sandbox_copy(
            &params.staged_file_path,
            &params.file_name,
            false,
            &self.cache_dir,
            &completed.media_id,
        )
        .await?;
        let sandbox_str = sandbox.to_string_lossy().into_owned();
        let row = build_e2ee_uploaded_cache_row(params, main_enc, &completed, &sandbox_str);
        self.storage.writer().upsert_media_cache(row).await?;
        self.emit_progress(
            &params.client_msg_id,
            main_enc.plaintext_bytes,
            main_enc.plaintext_bytes,
            MediaTransferState::Completed,
            Some(sandbox_str),
        );
        Ok(super::upload_helpers::build_e2ee_uploaded_result(
            params,
            main_enc,
            enc_thumb.map(|(_, e)| e),
            completed.media_id,
            sandbox,
        ))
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
        let tid = job
            .transfer_id_override
            .as_deref()
            .unwrap_or(&presign.media_id);
        self.upload_presigned_objects(
            tid,
            &job.source_path,
            size_bytes,
            job.thumbnail_path.as_deref().zip(thumb_size),
            &presign,
        )
        .await?;

        let completed = self.http.complete_media_upload(&presign.media_id).await?;
        validate_media_id(&completed.media_id)?;
        let sandbox = finalize_sandbox_copy(
            &job.source_path,
            &job.file_name,
            job.remove_source_after_copy,
            &self.cache_dir,
            &completed.media_id,
        )
        .await?;
        let sandbox_str = sandbox.to_string_lossy().into_owned();
        let row = build_uploaded_cache_row(&job, &sha256_hex, &completed, &sandbox_str);
        self.storage.writer().upsert_media_cache(row).await?;
        self.emit_progress(
            tid,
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
            local_path: sandbox,
            thumbnail_path: job.thumbnail_path,
        })
    }

    async fn prepare_direct_job(
        &self,
        params: &UploadMediaParams,
    ) -> Result<(UploadJob, Option<PathBuf>), TransportError> {
        let max = if params.usage_scope == MediaUsageScope::Avatar {
            MAX_AVATAR_FILE_BYTES
        } else {
            MAX_MEDIA_FILE_BYTES
        };
        validate_file_size_limit(&params.local_file_path, max).await?;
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
        gen_thumb: bool,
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
            (job.width, job.height) = (Some(san.width), Some(san.height));
            (Some(tmp), san.is_gif)
        } else {
            let dims = validate_image_dimensions_async(
                job.source_path.clone(),
                ImageGuardScope::MainImage,
                ImageTransferDirection::Upload,
            )
            .await?;
            (job.width, job.height) = (Some(dims.width), Some(dims.height));
            (None, is_gif_file(&job.source_path))
        };
        if gen_thumb && !is_gif {
            self.ensure_cache_dir().await?;
            let tp = self.cache_dir.join(format!("thumb_{}.jpg", Uuid::now_v7()));
            match generate_safe_thumbnail_async(job.source_path.clone(), tp, 512).await {
                Ok(thumb) => job.thumbnail_path = Some(thumb.path),
                Err(err) => {
                    if let Some(tmp) = temp_san {
                        let _ = fs::remove_file(tmp).await;
                    }
                    return Err(err);
                }
            }
        }
        Ok(temp_san)
    }

    async fn upload_presigned_objects(
        &self,
        tid: &str,
        main_path: &Path,
        main_size: u64,
        thumb: Option<(&Path, u64)>,
        presign: &PresignMediaUploadResponse,
    ) -> Result<(), TransportError> {
        let (cancel_rx, _guard) = self.cancel_registry.register(tid);
        let main_spec = (
            presign.upload_url.as_str(),
            &presign.required_headers,
            main_path,
            main_size,
        );
        self.put_presigned_object(tid, main_spec, main_size, &cancel_rx)
            .await?;
        if let (Some((tp, t_sz)), Some(t_url)) = (thumb, presign.thumbnail_upload_url.as_deref()) {
            self.put_presigned_object(
                tid,
                (t_url, &presign.thumbnail_required_headers, tp, t_sz),
                main_size,
                &cancel_rx,
            )
            .await?;
        }
        Ok(())
    }

    async fn put_presigned_object(
        &self,
        tid: &str,
        (url, hdrs, path, size): (&str, &HashMap<String, String>, &Path, u64),
        progress_total: u64,
        cancel_rx: &watch::Receiver<bool>,
    ) -> Result<(), TransportError> {
        if *cancel_rx.borrow() {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "media upload cancelled",
            ));
        }
        if let Err(err) = stream_put_file(self, tid, url, hdrs, path, size, cancel_rx.clone()).await
        {
            if *cancel_rx.borrow() {
                return Err(err);
            }
            if err.code() != CoreErrorCode::Conflict {
                self.emit_progress(tid, 0, progress_total, MediaTransferState::Failed, None);
                return Err(err);
            }
        }
        Ok(())
    }
}

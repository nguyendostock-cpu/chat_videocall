//! `CME1` streaming E2EE staged media upload pipeline (`presign-upload` -> PUT -> `/complete`).

use std::path::{Path, PathBuf};

use tokio::fs;
use uuid::Uuid;

use crate::media::e2ee_stream::{EncryptedStreamResult, encrypt_file_streaming_async};
use crate::media::image_guard::{MAX_MEDIA_FILE_BYTES, MAX_THUMBNAIL_BYTES};
use crate::transport::{CoreErrorCode, MediaTransferState, TransportError};

use super::MediaTransferService;
use super::upload_helpers::{
    build_e2ee_presign_request, build_e2ee_uploaded_cache_row, build_e2ee_uploaded_result,
    finalize_sandbox_copy,
};
use super::upload_types::{UploadStagedE2eeMediaParams, UploadedE2eeMediaResult};
use super::validation::{build_contained_cache_path, validate_media_id};

impl MediaTransferService {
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
        Ok(build_e2ee_uploaded_result(
            params,
            main_enc,
            enc_thumb.map(|(_, e)| e),
            completed.media_id,
            sandbox,
        ))
    }
}

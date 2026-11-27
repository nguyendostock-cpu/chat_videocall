//! E2EE `CME1` media download pipeline: E2EE-room fail-closed guard (`SEC-W53-H01`), local key
//! lookup, SHA-256 verification, streaming AEAD decryption, post-decrypt guard (`SEC-W53-H02`),
//! and thumbnail/main cache isolation (`BUG-W53-002`, `MAJ-W53-02`, `SEC-W53-M02`).

use std::path::{Path, PathBuf};

use tokio::fs;
use uuid::Uuid;

use crate::media::decrypted_guard::{validate_decrypted_file_async, validate_decrypted_filename};
use crate::media::e2ee_stream::{DecryptedStreamResult, decrypt_file_streaming_async};
use crate::storage::MediaCacheRow;
use crate::sync::outbox::e2ee_media_meta::E2eeMediaCipherPayload;
use crate::transport::{
    CoreErrorCode, MediaDownloadUrlResponse, MediaTransferState, TransportError,
};

use super::MediaTransferService;
use super::download_e2ee_helpers::{
    LocalKeyState, PartSpec, infer_media_kind_from_mime, inv_err, is_conversation_e2ee_enabled,
    lookup_local_keys, resolve_part_spec, select_download_url, select_expected_sha256,
};
use super::stream_io::sanitize_cache_filename;
use super::validation::{
    assert_finalized_cache_path, build_contained_cache_path, resolve_usage_scope_and_expiry,
};

impl MediaTransferService {
    /// Checks local `e2ee_media` keys and E2EE room status against `info.is_encrypted` (fail-closed
    /// anti-downgrade); returns `Ok(Some(path))` if E2EE download completed, or `Ok(None)` for
    /// non-E2EE plaintext flow.
    pub(super) async fn try_download_e2ee_or_guard(
        &self,
        conversation_id: Option<&str>,
        media_id: &str,
        is_thumbnail: bool,
        info: &MediaDownloadUrlResponse,
        now_ms: i64,
    ) -> Result<Option<PathBuf>, TransportError> {
        let is_e2ee_room =
            is_conversation_e2ee_enabled(&self.storage, conversation_id, media_id).await?;
        let local = lookup_local_keys(&self.storage, conversation_id, media_id).await?;
        match (info.is_encrypted, local) {
            (false, LocalKeyState::Ready(_) | LocalKeyState::Incomplete) => Err(inv_err(
                "e2ee media downgrade rejected: unencrypted server response",
            )),
            (false, LocalKeyState::None) if is_e2ee_room => {
                Err(inv_err("e2ee room rejects unencrypted media download"))
            }
            (true, LocalKeyState::None | LocalKeyState::Incomplete) => Err(inv_err(
                "e2ee media keys missing from local message metadata",
            )),
            (true, LocalKeyState::Ready(payload)) => self
                .download_e2ee_file(
                    conversation_id,
                    media_id,
                    is_thumbnail,
                    info,
                    *payload,
                    now_ms,
                )
                .await
                .map(Some),
            (false, LocalKeyState::None) => Ok(None),
        }
    }

    async fn download_e2ee_file(
        &self,
        conversation_id: Option<&str>,
        media_id: &str,
        is_thumbnail: bool,
        info: &MediaDownloadUrlResponse,
        payload: E2eeMediaCipherPayload,
        now_ms: i64,
    ) -> Result<PathBuf, TransportError> {
        validate_decrypted_filename(&payload.file_name)?;
        let url = select_download_url(info, is_thumbnail)?;
        let spec = resolve_part_spec(&payload, is_thumbnail)?;
        if let Some(srv_sha) = select_expected_sha256(info, is_thumbnail)
            && !srv_sha.eq_ignore_ascii_case(spec.cipher_sha)
        {
            return Err(inv_err("e2ee media ciphertext sha256 mismatch with server"));
        }
        let (cipher_part, plain_part, final_path) = self
            .prepare_e2ee_paths(media_id, &payload.file_name, is_thumbnail)
            .await?;
        let emit_progress = !is_thumbnail;
        let _ = self
            .download_and_verify_sha256(
                media_id,
                url,
                &cipher_part,
                info.actual_size_bytes,
                spec.max_cipher,
                Some(spec.cipher_sha),
                emit_progress,
            )
            .await?;
        let kind = infer_media_kind_from_mime(&payload.mime_type);
        let (decrypted, verified_dims) = self
            .decrypt_and_guard_part(
                media_id,
                &cipher_part,
                &plain_part,
                &spec,
                kind,
                is_thumbnail,
                info.actual_size_bytes,
            )
            .await?;
        fs::rename(&plain_part, &final_path).await.map_err(|e| {
            TransportError::new(CoreErrorCode::Internal, format!("finalize e2ee: {e}"))
        })?;
        assert_finalized_cache_path(&self.cache_dir, &final_path)?;
        let final_str = final_path.to_string_lossy().into_owned();
        self.record_e2ee_cache(
            conversation_id,
            media_id,
            info,
            &payload,
            kind,
            is_thumbnail,
            decrypted,
            verified_dims,
            final_str,
            now_ms,
        )
        .await?;
        Ok(final_path)
    }

    async fn prepare_e2ee_paths(
        &self,
        media_id: &str,
        file_name: &str,
        is_thumbnail: bool,
    ) -> Result<(PathBuf, PathBuf, PathBuf), TransportError> {
        self.ensure_cache_dir().await?;
        let nonce = Uuid::now_v7();
        if is_thumbnail {
            let cipher_part = build_contained_cache_path(
                &self.cache_dir,
                &format!("{media_id}_thumb_{nonce}.cipher.part"),
            )?;
            let plain_part = build_contained_cache_path(
                &self.cache_dir,
                &format!("{media_id}_thumb_{nonce}.part"),
            )?;
            let final_path =
                build_contained_cache_path(&self.cache_dir, &format!("{media_id}_thumb.jpg"))?;
            return Ok((cipher_part, plain_part, final_path));
        }
        let cipher_part = build_contained_cache_path(
            &self.cache_dir,
            &format!("{media_id}_file_{nonce}.cipher.part"),
        )?;
        let plain_part = build_contained_cache_path(
            &self.cache_dir,
            &format!("{media_id}_file_{nonce}.plain.part"),
        )?;
        let final_path = build_contained_cache_path(
            &self.cache_dir,
            &format!("{media_id}_file_{}", sanitize_cache_filename(file_name)),
        )?;
        Ok((cipher_part, plain_part, final_path))
    }

    #[allow(clippy::too_many_arguments)]
    async fn decrypt_and_guard_part(
        &self,
        media_id: &str,
        cipher_part: &Path,
        plain_part: &Path,
        spec: &PartSpec<'_>,
        kind: &str,
        is_thumbnail: bool,
        expected_total: u64,
    ) -> Result<(DecryptedStreamResult, Option<(Option<i64>, Option<i64>)>), TransportError> {
        let emit_progress = !is_thumbnail;
        let dec = decrypt_file_streaming_async(
            cipher_part.to_path_buf(),
            plain_part.to_path_buf(),
            spec.key,
            spec.nonce,
            Some(spec.plain_sha.to_owned()),
            spec.max_plain,
        )
        .await;
        let _ = fs::remove_file(cipher_part).await;
        let decrypted = match dec {
            Ok(d) => d,
            Err(e) => {
                self.cleanup_failed_part(media_id, plain_part, expected_total, emit_progress)
                    .await;
                return Err(e);
            }
        };
        let dims = match validate_decrypted_file_async(
            plain_part.to_path_buf(),
            kind.to_owned(),
            is_thumbnail,
        )
        .await
        {
            Ok(d) => d.map(|v| (Some(i64::from(v.width)), Some(i64::from(v.height)))),
            Err(e) => {
                self.cleanup_failed_part(media_id, plain_part, expected_total, emit_progress)
                    .await;
                return Err(e);
            }
        };
        Ok((decrypted, dims))
    }

    #[allow(clippy::too_many_arguments)]
    async fn record_e2ee_cache(
        &self,
        conversation_id: Option<&str>,
        media_id: &str,
        info: &MediaDownloadUrlResponse,
        payload: &E2eeMediaCipherPayload,
        kind: &str,
        is_thumbnail: bool,
        decrypted: DecryptedStreamResult,
        verified_dims: Option<(Option<i64>, Option<i64>)>,
        final_str: String,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        let (usage_scope, expires_at_ms) =
            resolve_usage_scope_and_expiry(info.expires_at.as_deref(), conversation_id, now_ms);
        let payload_dims = (payload.width.map(i64::from), payload.height.map(i64::from));
        let (width, height) = if is_thumbnail {
            payload_dims
        } else {
            verified_dims.unwrap_or(payload_dims)
        };
        let tracked = if is_thumbnail {
            payload.plaintext_size_bytes.max(decrypted.plaintext_bytes)
        } else {
            decrypted.plaintext_bytes
        };
        self.storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: media_id.to_owned(),
                conversation_id: conversation_id.map(str::to_owned),
                file_name: payload.file_name.clone(),
                mime_type: payload.mime_type.clone(),
                size_bytes: i64::try_from(tracked).unwrap_or(i64::MAX),
                width,
                height,
                local_path: (!is_thumbnail).then(|| final_str.clone()),
                thumbnail_path: is_thumbnail.then(|| final_str.clone()),
                download_status: "READY".to_owned(),
                last_accessed_at_ms: now_ms,
                media_kind: kind.to_owned(),
                usage_scope,
                expires_at_ms,
                sha256_hex: (!is_thumbnail).then_some(decrypted.plaintext_sha256),
                is_encrypted: true,
                ..MediaCacheRow::default()
            })
            .await?;
        if !is_thumbnail {
            self.emit_progress(
                media_id,
                decrypted.plaintext_bytes,
                decrypted.plaintext_bytes,
                MediaTransferState::Completed,
                Some(final_str),
            );
        }
        Ok(())
    }
}

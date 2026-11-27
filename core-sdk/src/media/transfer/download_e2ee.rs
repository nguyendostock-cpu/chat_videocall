//! E2EE `CME1` media download pipeline: local key lookup, fail-closed downgrade guard,
//! SHA-256 verification, streaming AEAD decryption, post-decrypt guard, and caching.

use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension as _, params};
use tokio::fs;
use uuid::Uuid;

use crate::e2ee::aead::decode_b64_fixed;
use crate::media::decrypted_guard::validate_decrypted_file_async;
use crate::media::e2ee_stream::{
    AEAD_MAX_OVERHEAD_BYTES, AEAD_THUMB_MAX_OVERHEAD_BYTES, CME1_KEY_LEN, CME1_NONCE_PREFIX_LEN,
    DecryptedStreamResult, decrypt_file_streaming_async,
};
use crate::media::image_guard::{MAX_MEDIA_FILE_BYTES, MAX_THUMBNAIL_BYTES};
use crate::storage::MediaCacheRow;
use crate::sync::outbox::e2ee_media_meta::{
    E2eeMediaCipherPayload, extract_local_e2ee_media_payload, metadata_has_e2ee_media,
};
use crate::transport::{
    CoreErrorCode, MediaDownloadUrlResponse, MediaTransferState, TransportError,
};

use super::MediaTransferService;
use super::download::{infer_media_kind_from_mime, select_download_url, select_expected_sha256};
use super::stream_io::sanitize_cache_filename;
use super::validation::{
    assert_finalized_cache_path, build_contained_cache_path, resolve_usage_scope_and_expiry,
};

const SQL_META_CONV: &str = "SELECT metadata_json FROM messages WHERE conversation_id = ?1 AND media_id = ?2 ORDER BY local_rowid DESC LIMIT 1";
const SQL_META_ANY: &str =
    "SELECT metadata_json FROM messages WHERE media_id = ?1 ORDER BY local_rowid DESC LIMIT 1";

enum LocalKeyState {
    None,
    Incomplete,
    Ready(Box<E2eeMediaCipherPayload>),
}

struct PartSpec<'a> {
    key: [u8; CME1_KEY_LEN],
    nonce: [u8; CME1_NONCE_PREFIX_LEN],
    cipher_sha: &'a str,
    plain_sha: &'a str,
    max_cipher: u64,
    max_plain: u64,
}

impl MediaTransferService {
    /// Checks local `e2ee_media` keys against `info.is_encrypted` (fail-closed anti-downgrade);
    /// returns `Ok(Some(path))` if E2EE download completed, or `Ok(None)` for plaintext flow.
    pub(super) async fn try_download_e2ee_or_guard(
        &self,
        conversation_id: Option<&str>,
        media_id: &str,
        is_thumbnail: bool,
        info: &MediaDownloadUrlResponse,
        now_ms: i64,
    ) -> Result<Option<PathBuf>, TransportError> {
        let local = self.lookup_local_keys(conversation_id, media_id).await?;
        match (info.is_encrypted, local) {
            (false, LocalKeyState::Ready(_) | LocalKeyState::Incomplete) => Err(err(
                "e2ee media downgrade rejected: unencrypted server response",
            )),
            (true, LocalKeyState::None | LocalKeyState::Incomplete) => {
                Err(err("e2ee media keys missing from local message metadata"))
            }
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

    async fn lookup_local_keys(
        &self,
        conversation_id: Option<&str>,
        media_id: &str,
    ) -> Result<LocalKeyState, TransportError> {
        let (conv, mid) = (conversation_id.map(str::to_owned), media_id.to_owned());
        let raw_meta = self
            .storage
            .reader()
            .execute(move |conn| {
                if let Some(ref cid) = conv
                    && let Some(m) = conn
                        .query_row(SQL_META_CONV, params![cid, mid], |r| r.get(0))
                        .optional()?
                {
                    return Ok(Some(m));
                }
                conn.query_row(SQL_META_ANY, params![mid], |r| r.get::<_, String>(0))
                    .optional()
                    .map_err(Into::into)
            })
            .await?;
        let Some(meta) = raw_meta else {
            return Ok(LocalKeyState::None);
        };
        if let Some(p) = extract_local_e2ee_media_payload(&meta) {
            return Ok(LocalKeyState::Ready(Box::new(p)));
        }
        Ok(if metadata_has_e2ee_media(&meta) {
            LocalKeyState::Incomplete
        } else {
            LocalKeyState::None
        })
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
        let url = select_download_url(info, is_thumbnail)?;
        let spec = resolve_part_spec(&payload, is_thumbnail)?;
        if let Some(srv_sha) = select_expected_sha256(info, is_thumbnail)
            && !srv_sha.eq_ignore_ascii_case(spec.cipher_sha)
        {
            return Err(err("e2ee media ciphertext sha256 mismatch with server"));
        }
        let (cipher_part, plain_part, final_path) = self
            .prepare_e2ee_paths(media_id, &payload.file_name, is_thumbnail)
            .await?;
        let _ = self
            .download_and_verify_sha256(
                media_id,
                url,
                &cipher_part,
                info.actual_size_bytes,
                spec.max_cipher,
                Some(spec.cipher_sha),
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
            payload,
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
        let (sfx, nonce) = (if is_thumbnail { "thumb" } else { "file" }, Uuid::now_v7());
        let cipher_part = build_contained_cache_path(
            &self.cache_dir,
            &format!("{media_id}_{sfx}_{nonce}.cipher.part"),
        )?;
        let plain_part = build_contained_cache_path(
            &self.cache_dir,
            &format!("{media_id}_{sfx}_{nonce}.plain.part"),
        )?;
        let final_path = build_contained_cache_path(
            &self.cache_dir,
            &format!("{media_id}_{sfx}_{}", sanitize_cache_filename(file_name)),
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
                self.cleanup_failed_part(media_id, plain_part, expected_total)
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
                self.cleanup_failed_part(media_id, plain_part, expected_total)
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
        payload: E2eeMediaCipherPayload,
        kind: &str,
        is_thumbnail: bool,
        decrypted: DecryptedStreamResult,
        verified_dims: Option<(Option<i64>, Option<i64>)>,
        final_str: String,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        let (usage_scope, expires_at_ms) =
            resolve_usage_scope_and_expiry(info.expires_at.as_deref(), conversation_id, now_ms);
        let (width, height) = if is_thumbnail {
            (None, None)
        } else {
            verified_dims.unwrap_or((payload.width.map(i64::from), payload.height.map(i64::from)))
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
                file_name: payload.file_name,
                mime_type: payload.mime_type,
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
        self.emit_progress(
            media_id,
            decrypted.plaintext_bytes,
            decrypted.plaintext_bytes,
            MediaTransferState::Completed,
            Some(final_str),
        );
        Ok(())
    }
}

fn resolve_part_spec(
    p: &E2eeMediaCipherPayload,
    is_thumb: bool,
) -> Result<PartSpec<'_>, TransportError> {
    if is_thumb {
        let (key, nonce) = decode_pair(
            p.thumb_key_b64
                .as_deref()
                .ok_or_else(|| err("missing thumb_key_b64"))?,
            p.thumb_nonce_prefix_b64
                .as_deref()
                .ok_or_else(|| err("missing thumb_nonce_prefix_b64"))?,
        )?;
        let cipher_sha = p
            .thumb_ciphertext_sha256
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| err("missing thumb_ciphertext_sha256"))?;
        let plain_sha = p
            .thumb_plaintext_sha256
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| err("missing thumb_plaintext_sha256"))?;
        return Ok(PartSpec {
            key,
            nonce,
            cipher_sha,
            plain_sha,
            max_cipher: MAX_THUMBNAIL_BYTES + AEAD_THUMB_MAX_OVERHEAD_BYTES,
            max_plain: MAX_THUMBNAIL_BYTES,
        });
    }
    let (key, nonce) = decode_pair(&p.file_key_b64, &p.nonce_prefix_b64)?;
    Ok(PartSpec {
        key,
        nonce,
        cipher_sha: &p.ciphertext_sha256,
        plain_sha: &p.plaintext_sha256,
        max_cipher: MAX_MEDIA_FILE_BYTES + AEAD_MAX_OVERHEAD_BYTES,
        max_plain: MAX_MEDIA_FILE_BYTES,
    })
}

fn decode_pair(
    k_b64: &str,
    n_b64: &str,
) -> Result<([u8; CME1_KEY_LEN], [u8; CME1_NONCE_PREFIX_LEN]), TransportError> {
    let k = decode_b64_fixed::<CME1_KEY_LEN>(k_b64).map_err(|_| err("invalid e2ee key_b64"))?;
    let n = decode_b64_fixed::<CME1_NONCE_PREFIX_LEN>(n_b64)
        .map_err(|_| err("invalid e2ee nonce_b64"))?;
    Ok((k, n))
}

fn err(msg: &'static str) -> TransportError {
    TransportError::new(CoreErrorCode::InvalidInput, msg)
}

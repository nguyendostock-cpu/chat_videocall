//! Helper types, `Zeroize` + redacted `Debug` for [`PartSpec`], E2EE room/key lookup queries,
//! and download cache-row utilities for `download.rs` and `download_e2ee.rs`.

use std::fmt;

use rusqlite::{OptionalExtension as _, params};
use zeroize::Zeroize;

use crate::e2ee::aead::decode_b64_fixed;
use crate::media::e2ee_stream::{
    AEAD_MAX_OVERHEAD_BYTES, AEAD_THUMB_MAX_OVERHEAD_BYTES, CME1_KEY_LEN, CME1_NONCE_PREFIX_LEN,
};
use crate::media::image_guard::{MAX_MEDIA_FILE_BYTES, MAX_THUMBNAIL_BYTES};
use crate::storage::{LocalStorage, MediaCacheRow};
use crate::sync::outbox::e2ee_media_meta::{
    E2eeMediaCipherPayload, extract_local_e2ee_media_payload, metadata_has_e2ee_media,
};
use crate::transport::{CoreErrorCode, MediaDownloadUrlResponse, TransportError};

use super::validation::resolve_usage_scope_and_expiry;

const SQL_META_CONV: &str = "SELECT metadata_json FROM messages WHERE conversation_id = ?1 AND media_id = ?2 ORDER BY local_rowid DESC LIMIT 1";
const SQL_META_ANY: &str =
    "SELECT metadata_json FROM messages WHERE media_id = ?1 ORDER BY local_rowid DESC LIMIT 1";
const SQL_CONV_BY_MEDIA: &str =
    "SELECT conversation_id FROM messages WHERE media_id = ?1 ORDER BY local_rowid DESC LIMIT 1";
const SQL_CONV_E2EE_FLAG: &str = "SELECT e2ee_enabled FROM conversations WHERE id = ?1";

pub(super) enum LocalKeyState {
    None,
    Incomplete,
    Ready(Box<E2eeMediaCipherPayload>),
}

pub(crate) struct PartSpec<'a> {
    pub(crate) key: [u8; CME1_KEY_LEN],
    pub(crate) nonce: [u8; CME1_NONCE_PREFIX_LEN],
    pub(crate) cipher_sha: &'a str,
    pub(crate) plain_sha: &'a str,
    pub(crate) max_cipher: u64,
    pub(crate) max_plain: u64,
}

impl Zeroize for PartSpec<'_> {
    fn zeroize(&mut self) {
        self.key.zeroize();
        self.nonce.zeroize();
    }
}

impl Drop for PartSpec<'_> {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for PartSpec<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartSpec")
            .field("key", &"[REDACTED]")
            .field("nonce", &"[REDACTED]")
            .field("cipher_sha", &self.cipher_sha)
            .field("plain_sha", &self.plain_sha)
            .field("max_cipher", &self.max_cipher)
            .field("max_plain", &self.max_plain)
            .finish()
    }
}

pub(super) async fn is_conversation_e2ee_enabled(
    storage: &LocalStorage,
    conversation_id: Option<&str>,
    media_id: &str,
) -> Result<bool, TransportError> {
    let conv = if let Some(cid) = conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(cid.to_owned())
    } else {
        let mid = media_id.to_owned();
        storage
            .reader()
            .execute(move |conn| {
                conn.query_row(SQL_CONV_BY_MEDIA, params![mid], |r| r.get::<_, String>(0))
                    .optional()
                    .map_err(Into::into)
            })
            .await?
    };
    let Some(cid) = conv else {
        return Ok(false);
    };
    let meta_key = format!("e2ee_conv:{cid}");
    if let Some(raw) = storage.reader().get_local_meta(&meta_key).await?
        && raw.starts_with("1:")
    {
        return Ok(true);
    }
    let flag = storage
        .reader()
        .execute(move |conn| {
            conn.query_row(SQL_CONV_E2EE_FLAG, params![cid], |r| r.get::<_, i64>(0))
                .optional()
                .map_err(Into::into)
        })
        .await?;
    Ok(flag == Some(1))
}

pub(super) async fn lookup_local_keys(
    storage: &LocalStorage,
    conversation_id: Option<&str>,
    media_id: &str,
) -> Result<LocalKeyState, TransportError> {
    let (conv, mid) = (conversation_id.map(str::to_owned), media_id.to_owned());
    let raw_meta = storage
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

pub(super) fn resolve_part_spec(
    p: &E2eeMediaCipherPayload,
    is_thumb: bool,
) -> Result<PartSpec<'_>, TransportError> {
    if is_thumb {
        let (key, nonce) = decode_pair(
            p.thumb_key_b64
                .as_deref()
                .ok_or_else(|| inv_err("missing thumb_key_b64"))?,
            p.thumb_nonce_prefix_b64
                .as_deref()
                .ok_or_else(|| inv_err("missing thumb_nonce_prefix_b64"))?,
        )?;
        let cipher_sha = p
            .thumb_ciphertext_sha256
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| inv_err("missing thumb_ciphertext_sha256"))?;
        let plain_sha = p
            .thumb_plaintext_sha256
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| inv_err("missing thumb_plaintext_sha256"))?;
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
    let k = decode_b64_fixed::<CME1_KEY_LEN>(k_b64).map_err(|_| inv_err("invalid e2ee key_b64"))?;
    let n = decode_b64_fixed::<CME1_NONCE_PREFIX_LEN>(n_b64)
        .map_err(|_| inv_err("invalid e2ee nonce_b64"))?;
    Ok((k, n))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_plain_cache_row(
    conversation_id: Option<&str>,
    media_id: &str,
    info: &MediaDownloadUrlResponse,
    is_thumbnail: bool,
    downloaded_bytes: u64,
    verified_dims: (Option<i64>, Option<i64>),
    sha256_hex: String,
    final_path_str: &str,
    now_ms: i64,
) -> MediaCacheRow {
    let (usage_scope, expires_at_ms) =
        resolve_usage_scope_and_expiry(info.expires_at.as_deref(), conversation_id, now_ms);
    let (width, height) = if is_thumbnail {
        (None, None)
    } else {
        verified_dims
    };
    let tracked = if is_thumbnail {
        info.actual_size_bytes.max(downloaded_bytes)
    } else {
        downloaded_bytes
    };
    MediaCacheRow {
        media_id: media_id.to_owned(),
        conversation_id: conversation_id.map(str::to_owned),
        file_name: info.file_name.clone(),
        mime_type: info.detected_mime.clone(),
        size_bytes: i64::try_from(tracked).unwrap_or(i64::MAX),
        width,
        height,
        local_path: (!is_thumbnail).then(|| final_path_str.to_owned()),
        thumbnail_path: is_thumbnail.then(|| final_path_str.to_owned()),
        download_status: "READY".to_owned(),
        last_accessed_at_ms: now_ms,
        media_kind: infer_media_kind_from_mime(&info.detected_mime).to_owned(),
        usage_scope,
        expires_at_ms,
        sha256_hex: (!is_thumbnail).then_some(sha256_hex),
        ..MediaCacheRow::default()
    }
}

pub(super) fn select_download_url(
    info: &MediaDownloadUrlResponse,
    is_thumbnail: bool,
) -> Result<&str, TransportError> {
    if is_thumbnail {
        info.thumbnail_download_url.as_deref().ok_or_else(|| {
            TransportError::new(CoreErrorCode::NotFound, "thumbnail_download_url absent")
        })
    } else {
        Ok(&info.download_url)
    }
}

pub(super) fn select_expected_sha256(
    info: &MediaDownloadUrlResponse,
    is_thumbnail: bool,
) -> Option<&str> {
    let raw = if is_thumbnail {
        info.thumbnail_sha256_hex.as_deref()
    } else {
        info.sha256_hex.as_deref()
    };
    raw.map(str::trim).filter(|s| !s.is_empty())
}

pub(super) fn infer_media_kind_from_mime(mime: &str) -> &'static str {
    let lower = mime.to_ascii_lowercase();
    if lower.starts_with("image/") {
        "IMAGE"
    } else if lower.starts_with("video/") {
        "VIDEO"
    } else if lower.starts_with("audio/") {
        "AUDIO"
    } else {
        "FILE"
    }
}

pub(super) fn inv_err(msg: &'static str) -> TransportError {
    TransportError::new(CoreErrorCode::InvalidInput, msg)
}

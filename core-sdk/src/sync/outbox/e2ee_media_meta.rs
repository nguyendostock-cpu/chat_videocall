//! Shared `E2eeMediaCipherPayload` (`v: 1`) codec, deterministic pre-upload key persistence
//! (Crash Window `(b)` safety), local `metadata_json` assembly, sender-echo reconstruction,
//! manual `Zeroize` + `Drop`, and redacted `fmt::Debug` (`SEC-W53-M02`).

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use zeroize::{Zeroize, Zeroizing};

use crate::e2ee::aead::{decode_b64_fixed, encode_b64};
use crate::media::e2ee_stream::{
    CME1_KEY_LEN, CME1_NONCE_PREFIX_LEN, generate_e2ee_media_key_and_nonce,
};
use crate::transport::{CoreErrorCode, TransportError};

use super::domain::OutboundMediaMeta;

pub(crate) const E2EE_MEDIA_PAYLOAD_VERSION: u32 = 1;

/// Wire JSON payload encrypted inside `e2ee_ciphertext` for E2EE `MEDIA` messages (`v == 1`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct E2eeMediaCipherPayload {
    pub(crate) v: u32,
    #[serde(default)]
    pub(crate) caption: String,
    pub(crate) file_name: String,
    pub(crate) mime_type: String,
    pub(crate) plaintext_size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) height: Option<u32>,
    #[serde(default)]
    pub(crate) has_thumbnail: bool,
    pub(crate) file_key_b64: String,
    pub(crate) nonce_prefix_b64: String,
    pub(crate) plaintext_sha256: String,
    pub(crate) ciphertext_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) thumb_key_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) thumb_nonce_prefix_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) thumb_plaintext_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) thumb_ciphertext_sha256: Option<String>,
}

impl Zeroize for E2eeMediaCipherPayload {
    fn zeroize(&mut self) {
        self.caption.zeroize();
        self.file_key_b64.zeroize();
        self.nonce_prefix_b64.zeroize();
        self.thumb_key_b64.zeroize();
        self.thumb_nonce_prefix_b64.zeroize();
    }
}

impl Drop for E2eeMediaCipherPayload {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for E2eeMediaCipherPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("E2eeMediaCipherPayload")
            .field("v", &self.v)
            .field("caption", &"[REDACTED]")
            .field("file_name", &self.file_name)
            .field("mime_type", &self.mime_type)
            .field("plaintext_size_bytes", &self.plaintext_size_bytes)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("has_thumbnail", &self.has_thumbnail)
            .field("file_key_b64", &"[REDACTED]")
            .field("nonce_prefix_b64", &"[REDACTED]")
            .field("thumb_key_b64", &"[REDACTED]")
            .field("thumb_nonce_prefix_b64", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

/// Pre-upload keys persisted at enqueue so Crash Window `(b)` retries are bit-identical.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_field_names)]
pub(crate) struct StagedE2eeMediaKeys {
    pub(crate) file_key_b64: String,
    pub(crate) nonce_prefix_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) thumb_key_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) thumb_nonce_prefix_b64: Option<String>,
}

impl Zeroize for StagedE2eeMediaKeys {
    fn zeroize(&mut self) {
        self.file_key_b64.zeroize();
        self.nonce_prefix_b64.zeroize();
        self.thumb_key_b64.zeroize();
        self.thumb_nonce_prefix_b64.zeroize();
    }
}

impl Drop for StagedE2eeMediaKeys {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for StagedE2eeMediaKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StagedE2eeMediaKeys")
            .field("file_key_b64", &"[REDACTED]")
            .field("nonce_prefix_b64", &"[REDACTED]")
            .field("thumb_key_b64", &"[REDACTED]")
            .field("thumb_nonce_prefix_b64", &"[REDACTED]")
            .finish()
    }
}

/// Decoded binary key material for `CME1` encryption or decryption.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DecodedE2eeMediaKeys {
    pub(crate) file_key: [u8; CME1_KEY_LEN],
    pub(crate) nonce_prefix: [u8; CME1_NONCE_PREFIX_LEN],
    pub(crate) thumb_key: Option<[u8; CME1_KEY_LEN]>,
    pub(crate) thumb_nonce_prefix: Option<[u8; CME1_NONCE_PREFIX_LEN]>,
}

impl Zeroize for DecodedE2eeMediaKeys {
    fn zeroize(&mut self) {
        self.file_key.zeroize();
        self.nonce_prefix.zeroize();
        self.thumb_key.zeroize();
        self.thumb_nonce_prefix.zeroize();
    }
}

impl Drop for DecodedE2eeMediaKeys {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for DecodedE2eeMediaKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodedE2eeMediaKeys")
            .field("file_key", &"[REDACTED]")
            .field("nonce_prefix", &"[REDACTED]")
            .field("thumb_key", &"[REDACTED]")
            .field("thumb_nonce_prefix", &"[REDACTED]")
            .finish()
    }
}

pub(crate) fn generate_staged_e2ee_media_keys(
    has_thumbnail: bool,
) -> Result<StagedE2eeMediaKeys, TransportError> {
    let (main_key, main_nonce) = generate_e2ee_media_key_and_nonce()?;
    let (main_key, main_nonce) = (Zeroizing::new(main_key), Zeroizing::new(main_nonce));
    let (tk, tn) = if has_thumbnail {
        let (thumb_key, thumb_nonce) = generate_e2ee_media_key_and_nonce()?;
        let (thumb_key, thumb_nonce) = (Zeroizing::new(thumb_key), Zeroizing::new(thumb_nonce));
        (
            Some(encode_b64(&*thumb_key)),
            Some(encode_b64(&*thumb_nonce)),
        )
    } else {
        (None, None)
    };
    Ok(StagedE2eeMediaKeys {
        file_key_b64: encode_b64(&*main_key),
        nonce_prefix_b64: encode_b64(&*main_nonce),
        thumb_key_b64: tk,
        thumb_nonce_prefix_b64: tn,
    })
}

pub(crate) fn decode_staged_e2ee_media_keys(
    keys: &StagedE2eeMediaKeys,
) -> Result<DecodedE2eeMediaKeys, TransportError> {
    let dec_k = |s: &str| decode_b64_fixed::<CME1_KEY_LEN>(s).map_err(|_| err("invalid key_b64"));
    let dec_n =
        |s: &str| decode_b64_fixed::<CME1_NONCE_PREFIX_LEN>(s).map_err(|_| err("invalid nonce"));
    Ok(DecodedE2eeMediaKeys {
        file_key: dec_k(&keys.file_key_b64)?,
        nonce_prefix: dec_n(&keys.nonce_prefix_b64)?,
        thumb_key: keys.thumb_key_b64.as_deref().map(dec_k).transpose()?,
        thumb_nonce_prefix: keys
            .thumb_nonce_prefix_b64
            .as_deref()
            .map(dec_n)
            .transpose()?,
    })
}

#[must_use]
pub(crate) fn build_staged_e2ee_media_metadata(
    media: &OutboundMediaMeta,
    keys: &StagedE2eeMediaKeys,
) -> String {
    serde_json::json!({
        "e2ee": true,
        "media": build_media_object(media),
        "e2ee_media": {
            "v": E2EE_MEDIA_PAYLOAD_VERSION,
            "file_name": media.file_name,
            "mime_type": media.mime_type,
            "plaintext_size_bytes": media.size_bytes,
            "width": (media.width > 0).then_some(media.width),
            "height": (media.height > 0).then_some(media.height),
            "has_thumbnail": media.has_thumbnail,
            "file_key_b64": keys.file_key_b64,
            "nonce_prefix_b64": keys.nonce_prefix_b64,
            "thumb_key_b64": keys.thumb_key_b64,
            "thumb_nonce_prefix_b64": keys.thumb_nonce_prefix_b64,
        },
    })
    .to_string()
}

#[must_use]
pub(crate) fn extract_staged_e2ee_media_keys(raw_json: &str) -> Option<StagedE2eeMediaKeys> {
    let root: Value = serde_json::from_str(raw_json).ok()?;
    serde_json::from_value(root.get("e2ee_media")?.clone()).ok()
}

#[must_use]
pub(crate) fn metadata_has_e2ee_media(raw_json: &str) -> bool {
    serde_json::from_str::<Value>(raw_json)
        .ok()
        .and_then(|v| v.get("e2ee_media").map(Value::is_object))
        .unwrap_or(false)
}

#[must_use]
pub(crate) fn build_bound_e2ee_media_metadata(
    existing_json: Option<&str>,
    media_id: Option<&str>,
    payload: &E2eeMediaCipherPayload,
) -> String {
    let mut map = existing_json
        .and_then(|raw| serde_json::from_str::<Map<String, Value>>(raw).ok())
        .unwrap_or_default();
    map.remove("e2ee_desync");
    map.insert("e2ee".to_owned(), Value::Bool(true));
    let resolved_id = media_id
        .filter(|s| !s.is_empty())
        .or_else(|| map.get("media")?.get("media_id")?.as_str())
        .unwrap_or_default()
        .to_owned();
    let media_meta = OutboundMediaMeta {
        media_id: resolved_id,
        file_name: payload.file_name.clone(),
        mime_type: payload.mime_type.clone(),
        size_bytes: payload.plaintext_size_bytes,
        width: payload.width.unwrap_or(0),
        height: payload.height.unwrap_or(0),
        has_thumbnail: payload.has_thumbnail,
        local_file_path: None,
    };
    map.insert("media".to_owned(), build_media_object(&media_meta));
    let mut stored = payload.clone();
    stored.caption.clear();
    if let Ok(val) = serde_json::to_value(&stored) {
        map.insert("e2ee_media".to_owned(), val);
    }
    Value::Object(map).to_string()
}

#[must_use]
pub(crate) fn parse_e2ee_media_cipher_payload(raw_json: &str) -> Option<E2eeMediaCipherPayload> {
    validate_payload(serde_json::from_str(raw_json).ok()?)
}

#[must_use]
pub(crate) fn extract_local_e2ee_media_payload(raw_json: &str) -> Option<E2eeMediaCipherPayload> {
    let root: Value = serde_json::from_str(raw_json).ok()?;
    validate_payload(serde_json::from_value(root.get("e2ee_media")?.clone()).ok()?)
}

#[must_use]
pub(crate) fn reconstruct_e2ee_media_payload_json(
    metadata_json: &str,
    caption: Option<&str>,
) -> Option<String> {
    let mut payload = extract_local_e2ee_media_payload(metadata_json)?;
    caption.unwrap_or_default().clone_into(&mut payload.caption);
    serde_json::to_string(&payload).ok()
}

fn validate_payload(p: E2eeMediaCipherPayload) -> Option<E2eeMediaCipherPayload> {
    (p.v == E2EE_MEDIA_PAYLOAD_VERSION
        && !p.file_key_b64.trim().is_empty()
        && !p.nonce_prefix_b64.trim().is_empty()
        && !p.plaintext_sha256.trim().is_empty()
        && !p.ciphertext_sha256.trim().is_empty())
    .then_some(p)
}

fn build_media_object(m: &OutboundMediaMeta) -> Value {
    serde_json::json!({
        "media_id": m.media_id, "file_name": m.file_name, "mime_type": m.mime_type,
        "size_bytes": m.size_bytes, "width": m.width, "height": m.height, "has_thumbnail": m.has_thumbnail,
    })
}

fn err(msg: &'static str) -> TransportError {
    TransportError::new(CoreErrorCode::InvalidInput, msg)
}

#[cfg(test)]
#[path = "tests/e2ee_media_tests.rs"]
mod tests;

//! Pure Functional Core for media object keys, size/dimension guards, Magic Bytes & byte ranges.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use uuid::Uuid;

use chat_common::config::MAX_ATTACHMENT_BYTES;
use chat_common::error::AppError;

use super::types::{
    AEAD_MAX_OVERHEAD_BYTES, AEAD_THUMB_MAX_OVERHEAD_BYTES, MAX_AVATAR_BYTES, MAX_IMAGE_DIMENSION,
    MAX_THUMBNAIL_BYTES, MediaKindDto, MediaObjectRecord, MediaUsageScope, PresignUploadRequest,
    ValidatedPresignMeta,
};

pub(super) use super::magic_bytes::{validate_main_magic_bytes, validate_thumbnail_magic_bytes};

/// Returns the maximum permitted main object byte length for `(scope, is_encrypted)`.
#[must_use]
pub(crate) const fn max_main_payload_bytes(scope: MediaUsageScope, is_encrypted: bool) -> u64 {
    match scope {
        MediaUsageScope::Message if is_encrypted => MAX_ATTACHMENT_BYTES + AEAD_MAX_OVERHEAD_BYTES,
        MediaUsageScope::Message => MAX_ATTACHMENT_BYTES,
        MediaUsageScope::Avatar => MAX_AVATAR_BYTES,
    }
}

/// Returns the maximum permitted thumbnail byte length for `is_encrypted`.
#[must_use]
pub(crate) const fn max_thumbnail_payload_bytes(is_encrypted: bool) -> u64 {
    if is_encrypted {
        MAX_THUMBNAIL_BYTES + AEAD_THUMB_MAX_OVERHEAD_BYTES
    } else {
        MAX_THUMBNAIL_BYTES
    }
}

/// Generates canonical object keys: `msg/YYYY-MM-DD/<id>` vs `avatar/<owner>/<id>`.
#[must_use]
pub fn build_media_object_keys(
    scope: MediaUsageScope,
    owner_id: Uuid,
    media_id: Uuid,
    date: NaiveDate,
    has_thumbnail: bool,
) -> (String, Option<String>) {
    let base = match scope {
        MediaUsageScope::Message => format!(
            "msg/{:04}-{:02}-{:02}/{media_id}",
            date.year(),
            date.month(),
            date.day()
        ),
        MediaUsageScope::Avatar => format!("avatar/{owner_id}/{media_id}"),
    };
    let thumb = has_thumbnail.then(|| format!("{base}_thumb"));
    (base, thumb)
}

/// Parses a single HTTP `Range: bytes=...` header into an inclusive `(start, end)` byte range.
#[must_use]
pub fn parse_single_byte_range(header_val: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = header_val.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start_str, end_str) = spec.split_once('-')?;
    let last_byte = total_len.saturating_sub(1);

    if start_str.is_empty() {
        let suffix: u64 = end_str.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        return Some((total_len.saturating_sub(suffix), last_byte));
    }

    let start: u64 = start_str.trim().parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_str.trim().is_empty() {
        last_byte
    } else {
        end_str.trim().parse::<u64>().ok()?.min(last_byte)
    };
    (end >= start).then_some((start, end))
}

/// Validates a 64-char hex SHA-256 string and normalizes to lowercase.
pub(crate) fn validate_sha256_hex(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::InvalidInput {
            message: "sha256_hex must be a 64-character hexadecimal string".to_owned(),
        });
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Validates all presign request constraints (name, sha256, scope size cap, dimensions & thumbnail).
pub(crate) fn validate_presign_input(
    req: &PresignUploadRequest,
) -> Result<ValidatedPresignMeta, AppError> {
    let clean_name = req.file_name.trim().to_owned();
    if clean_name.is_empty() || clean_name.chars().count() > 255 {
        return Err(AppError::InvalidInput {
            message: "file_name must be 1..=255 characters".to_owned(),
        });
    }
    let file_name = if req.is_encrypted {
        "encrypted.bin".to_owned()
    } else {
        clean_name
    };
    let sha256_hex = validate_sha256_hex(&req.sha256_hex)?;
    validate_scope_and_size(req)?;
    validate_image_dimensions(req.width, req.height)?;
    let (thumb_bytes, thumbnail_sha256_hex) = validate_thumbnail_input(
        req.has_thumbnail,
        req.thumbnail_size_bytes,
        req.thumbnail_sha256_hex.as_deref(),
        req.is_encrypted,
    )?;

    let total_reserved_bytes = req
        .declared_size_bytes
        .checked_add(thumb_bytes)
        .ok_or_else(|| AppError::PayloadTooLarge {
            message: "total media size overflow".to_owned(),
        })?;
    Ok(ValidatedPresignMeta {
        file_name,
        sha256_hex,
        thumbnail_sha256_hex,
        total_reserved_bytes,
    })
}

/// Checks whether a replayed presign request matches the existing row's idempotency fingerprint.
#[must_use]
pub(crate) fn matches_idempotency_fingerprint(
    existing: &MediaObjectRecord,
    body: &PresignUploadRequest,
    meta: &ValidatedPresignMeta,
) -> bool {
    existing.usage_scope == body.usage_scope.as_db_str()
        && existing.conversation_id == body.conversation_id
        && i64::try_from(body.declared_size_bytes).ok() == Some(existing.declared_size_bytes)
        && existing.sha256_hex.as_deref().map(str::trim) == Some(meta.sha256_hex.as_str())
        && existing.thumbnail_sha256_hex.as_deref().map(str::trim)
            == meta.thumbnail_sha256_hex.as_deref()
        && existing.media_kind == body.media_kind.as_db_str()
        && existing.thumbnail_object_key.is_some() == body.has_thumbnail
        && existing.is_encrypted == body.is_encrypted
}

/// Parses optional `x-amz-content-sha256`; returns `Ok(None)` when absent or `UNSIGNED-PAYLOAD`.
pub(crate) fn parse_content_sha256_header(
    raw_header: Option<&str>,
) -> Result<Option<String>, AppError> {
    let Some(raw) = raw_header else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed == "UNSIGNED-PAYLOAD" {
        return Ok(None);
    }
    Ok(Some(validate_sha256_hex(trimmed)?))
}

/// Verifies streamed payload SHA-256 against persisted metadata and optional request header digest.
pub(crate) fn verify_upload_sha256(
    actual_sha256_hex: &str,
    expected_record_sha256: Option<&str>,
    expected_header_sha256: Option<&str>,
) -> Result<(), AppError> {
    if let Some(expected_rec) = expected_record_sha256
        && actual_sha256_hex != expected_rec.trim().to_ascii_lowercase()
    {
        return Err(AppError::InvalidInput {
            message: "Uploaded payload SHA-256 does not match declared digest".to_owned(),
        });
    }
    if let Some(expected_hdr) = expected_header_sha256
        && actual_sha256_hex != expected_hdr
    {
        return Err(AppError::InvalidInput {
            message: "Uploaded payload SHA-256 does not match x-amz-content-sha256 header"
                .to_owned(),
        });
    }
    Ok(())
}

/// Builds a `LocalFsStorage` upload or download stream URL.
#[must_use]
pub(crate) fn build_local_stream_url(
    base: &str,
    media_id: Uuid,
    is_upload: bool,
    is_thumb: bool,
) -> String {
    let suffix = if is_upload { "upload-stream" } else { "stream" };
    let query = if is_thumb { "?part=thumbnail" } else { "" };
    format!("{base}/api/v1/media/{media_id}/{suffix}{query}")
}

/// Converts header `(name, value)` pairs into a sorted `BTreeMap`.
#[must_use]
pub(crate) fn headers_to_map(pairs: Vec<(String, String)>) -> BTreeMap<String, String> {
    pairs.into_iter().collect()
}

fn validate_scope_and_size(req: &PresignUploadRequest) -> Result<(), AppError> {
    if req.declared_size_bytes == 0 {
        return Err(AppError::InvalidInput {
            message: "declared_size_bytes must be >= 1".to_owned(),
        });
    }
    match req.usage_scope {
        MediaUsageScope::Message => {
            if req.conversation_id.is_none() {
                return Err(AppError::InvalidInput {
                    message: "conversation_id is required for MESSAGE uploads".to_owned(),
                });
            }
            let max_bytes = max_main_payload_bytes(MediaUsageScope::Message, req.is_encrypted);
            if req.declared_size_bytes > max_bytes {
                return Err(AppError::PayloadTooLarge {
                    message: format!("MESSAGE attachment exceeds {max_bytes} bytes"),
                });
            }
        }
        MediaUsageScope::Avatar => {
            if req.is_encrypted {
                return Err(AppError::InvalidInput {
                    message: "AVATAR uploads cannot set is_encrypted=true".to_owned(),
                });
            }
            if req.media_kind != MediaKindDto::Image {
                return Err(AppError::InvalidInput {
                    message: "AVATAR uploads must use media_kind=IMAGE".to_owned(),
                });
            }
            if req.declared_size_bytes > MAX_AVATAR_BYTES {
                return Err(AppError::PayloadTooLarge {
                    message: format!("AVATAR exceeds maximum {MAX_AVATAR_BYTES} bytes"),
                });
            }
        }
    }
    Ok(())
}

fn validate_image_dimensions(width: Option<u32>, height: Option<u32>) -> Result<(), AppError> {
    if width.is_some_and(|w| w == 0 || w > MAX_IMAGE_DIMENSION)
        || height.is_some_and(|h| h == 0 || h > MAX_IMAGE_DIMENSION)
    {
        return Err(AppError::InvalidInput {
            message: format!("image dimensions must be within 1..={MAX_IMAGE_DIMENSION}"),
        });
    }
    Ok(())
}

fn validate_thumbnail_input(
    has_thumbnail: bool,
    thumbnail_size_bytes: Option<u64>,
    thumbnail_sha256_hex: Option<&str>,
    is_encrypted: bool,
) -> Result<(u64, Option<String>), AppError> {
    if !has_thumbnail {
        if thumbnail_size_bytes.is_some() {
            return Err(AppError::InvalidInput {
                message: "thumbnail_size_bytes must be omitted when has_thumbnail is false"
                    .to_owned(),
            });
        }
        if thumbnail_sha256_hex.is_some() {
            return Err(AppError::InvalidInput {
                message: "thumbnail_sha256_hex must be omitted when has_thumbnail is false"
                    .to_owned(),
            });
        }
        return Ok((0, None));
    }
    let size = thumbnail_size_bytes.ok_or_else(|| AppError::InvalidInput {
        message: "thumbnail_size_bytes is required when has_thumbnail is true".to_owned(),
    })?;
    if size == 0 {
        return Err(AppError::InvalidInput {
            message: "thumbnail_size_bytes must be >= 1".to_owned(),
        });
    }
    let max_thumb = max_thumbnail_payload_bytes(is_encrypted);
    if size > max_thumb {
        return Err(AppError::PayloadTooLarge {
            message: format!("thumbnail exceeds maximum {max_thumb} bytes"),
        });
    }
    let normalized_sha = thumbnail_sha256_hex.map(validate_sha256_hex).transpose()?;
    Ok((size, normalized_sha))
}

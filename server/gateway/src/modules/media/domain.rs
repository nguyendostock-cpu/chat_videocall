//! Pure Functional Core for media object keys, size/dimension guards, Magic Bytes & byte ranges.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use uuid::Uuid;

use chat_common::config::MAX_ATTACHMENT_BYTES;
use chat_common::error::AppError;

use super::types::{
    MAX_AVATAR_BYTES, MAX_IMAGE_DIMENSION, MAX_THUMBNAIL_BYTES, MediaKindDto, MediaUsageScope,
    PresignUploadRequest, ValidatedPresignMeta,
};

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

/// Validates main object Magic Bytes via `infer` and rejects spoofed HTML/SVG/executables.
pub fn validate_main_magic_bytes(
    media_kind: MediaKindDto,
    usage_scope: MediaUsageScope,
    header_bytes: &[u8],
) -> Result<String, AppError> {
    if contains_dangerous_magic_or_markup(header_bytes) {
        return Err(AppError::InvalidInput {
            message: "Rejected unsafe or spoofed file content".to_owned(),
        });
    }

    let inferred = infer::get(header_bytes).map(|kind| kind.mime_type());
    if inferred.is_some_and(is_forbidden_mime) {
        return Err(AppError::InvalidInput {
            message: "Rejected executable or active markup MIME type".to_owned(),
        });
    }

    match media_kind {
        MediaKindDto::Image => validate_image_mime(usage_scope, inferred),
        MediaKindDto::Video => validate_video_mime(inferred),
        MediaKindDto::Audio => validate_audio_mime(inferred),
        MediaKindDto::File => Ok(validate_generic_file_mime(header_bytes, inferred)),
    }
}

/// Strictly validates thumbnail Magic Bytes: ONLY `image/jpeg`, `image/png`, or `image/webp` (`HRK-G2-01`).
pub fn validate_thumbnail_magic_bytes(header_bytes: &[u8]) -> Result<String, AppError> {
    if contains_dangerous_magic_or_markup(header_bytes) {
        return Err(AppError::InvalidInput {
            message: "Thumbnail rejected: unsafe or spoofed content".to_owned(),
        });
    }
    match infer::get(header_bytes).map(|k| k.mime_type()) {
        Some(mime @ ("image/jpeg" | "image/png" | "image/webp")) => Ok(mime.to_owned()),
        _ => Err(AppError::InvalidInput {
            message: "Thumbnail Magic Bytes must be image/jpeg, image/png, or image/webp"
                .to_owned(),
        }),
    }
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
    let sha256_hex = validate_sha256_hex(&req.sha256_hex)?;
    validate_scope_and_size(req)?;
    validate_image_dimensions(req.width, req.height)?;
    let (thumb_bytes, thumbnail_sha256_hex) = validate_thumbnail_input(
        req.has_thumbnail,
        req.thumbnail_size_bytes,
        req.thumbnail_sha256_hex.as_deref(),
    )?;

    let total_reserved_bytes = req
        .declared_size_bytes
        .checked_add(thumb_bytes)
        .ok_or_else(|| AppError::PayloadTooLarge {
            message: "total media size overflow".to_owned(),
        })?;
    Ok(ValidatedPresignMeta {
        file_name: clean_name,
        sha256_hex,
        thumbnail_sha256_hex,
        total_reserved_bytes,
    })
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
            if req.declared_size_bytes > MAX_ATTACHMENT_BYTES {
                return Err(AppError::PayloadTooLarge {
                    message: format!("MESSAGE attachment exceeds {MAX_ATTACHMENT_BYTES} bytes"),
                });
            }
        }
        MediaUsageScope::Avatar => {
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
    if size > MAX_THUMBNAIL_BYTES {
        return Err(AppError::PayloadTooLarge {
            message: format!("thumbnail exceeds maximum {MAX_THUMBNAIL_BYTES} bytes"),
        });
    }
    let normalized_sha = thumbnail_sha256_hex.map(validate_sha256_hex).transpose()?;
    Ok((size, normalized_sha))
}

fn contains_dangerous_magic_or_markup(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let is_exec = bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"MZ")
        || bytes.starts_with(b"\xfe\xed\xfa\xce")
        || bytes.starts_with(b"\xfe\xed\xfa\xcf")
        || bytes.starts_with(b"\xce\xfa\xed\xfe")
        || bytes.starts_with(b"\xcf\xfa\xed\xfe")
        || bytes.starts_with(b"\xca\xfe\xba\xbe")
        || bytes.starts_with(b"\x00asm")
        || bytes.starts_with(b"#!");
    if is_exec {
        return true;
    }
    let peek_len = bytes.len().min(512);
    let prefix = bytes.get(..peek_len).unwrap_or(bytes);
    let lower = String::from_utf8_lossy(prefix).to_ascii_lowercase();
    let trimmed = lower.trim_start_matches([' ', '\t', '\r', '\n', '\u{feff}']);
    trimmed.starts_with("<!doctype html")
        || trimmed.starts_with("<html")
        || trimmed.starts_with("<script")
        || trimmed.starts_with("<svg")
        || trimmed.contains("<svg")
        || trimmed.contains("<script")
}

fn is_forbidden_mime(mime: &str) -> bool {
    matches!(
        mime,
        "text/html"
            | "image/svg+xml"
            | "application/x-executable"
            | "application/x-elf"
            | "application/x-sharedlib"
            | "application/x-mach-binary"
            | "application/vnd.microsoft.portable-executable"
            | "application/x-msdownload"
            | "application/x-sh"
            | "application/wasm"
    )
}

fn validate_image_mime(
    usage_scope: MediaUsageScope,
    inferred: Option<&str>,
) -> Result<String, AppError> {
    let allowed = match (usage_scope, inferred) {
        (MediaUsageScope::Avatar, Some("image/jpeg" | "image/png" | "image/webp"))
        | (
            MediaUsageScope::Message,
            Some("image/jpeg" | "image/png" | "image/webp" | "image/gif"),
        ) => inferred,
        _ => None,
    };
    allowed
        .map(str::to_owned)
        .ok_or_else(|| AppError::InvalidInput {
            message: "Image Magic Bytes do not match an allowed raster image format".to_owned(),
        })
}

fn validate_video_mime(inferred: Option<&str>) -> Result<String, AppError> {
    match inferred {
        Some(mime @ ("video/mp4" | "video/webm" | "video/quicktime" | "video/x-matroska")) => {
            Ok(mime.to_owned())
        }
        _ => Err(AppError::InvalidInput {
            message: "Video Magic Bytes do not match an allowed video format".to_owned(),
        }),
    }
}

fn validate_audio_mime(inferred: Option<&str>) -> Result<String, AppError> {
    match inferred {
        Some(
            mime @ ("audio/mpeg" | "audio/ogg" | "audio/opus" | "audio/x-wav" | "audio/wav"
            | "audio/mp4" | "audio/m4a" | "audio/aac" | "audio/x-flac" | "audio/flac"
            | "video/webm"),
        ) => Ok(mime.to_owned()),
        _ => Err(AppError::InvalidInput {
            message: "Audio Magic Bytes do not match an allowed audio format".to_owned(),
        }),
    }
}

fn validate_generic_file_mime(header_bytes: &[u8], inferred: Option<&str>) -> String {
    if let Some(mime) = inferred {
        return mime.to_owned();
    }
    if std::str::from_utf8(header_bytes).is_ok() {
        return "text/plain".to_owned();
    }
    "application/octet-stream".to_owned()
}

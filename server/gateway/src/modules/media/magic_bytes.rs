//! Pure Magic Bytes inspection & spoof/executable/active-markup guards (`HRK-G2-01`).

use chat_common::error::AppError;

use super::types::{MediaKindDto, MediaUsageScope};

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

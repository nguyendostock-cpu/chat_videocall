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

const MARKUP_SNIFF_LIMIT: usize = 8_192;

const DANGEROUS_MARKUP_TOKENS: &[&str] = &[
    "<script",
    "<svg",
    "<html",
    "<!doctype",
    "<?xml",
    "<head",
    "<body",
    "<iframe",
    "<object",
    "<embed",
    "<meta",
    "<img",
    "<math",
    "javascript:",
];

pub(crate) fn contains_dangerous_magic_or_markup(bytes: &[u8]) -> bool {
    if bytes.is_empty() || is_executable_magic(bytes) {
        return true;
    }
    let sample = bytes
        .get(..bytes.len().min(MARKUP_SNIFF_LIMIT))
        .unwrap_or(bytes);

    if let Some(le_bytes) = sample.strip_prefix(&[0xFF, 0xFE]) {
        if contains_dangerous_markup_in_text(&decode_utf16_ascii(le_bytes, true))
            || contains_dangerous_markup_in_text(&normalize_ascii_lowercase(le_bytes))
        {
            return true;
        }
        return false;
    }
    if let Some(be_bytes) = sample.strip_prefix(&[0xFE, 0xFF]) {
        if contains_dangerous_markup_in_text(&decode_utf16_ascii(be_bytes, false))
            || contains_dangerous_markup_in_text(&normalize_ascii_lowercase(be_bytes))
        {
            return true;
        }
        return false;
    }

    if contains_dangerous_markup_in_text(&normalize_ascii_lowercase(sample)) {
        return true;
    }
    if sample.contains(&0) {
        if contains_dangerous_markup_in_text(&decode_utf16_ascii(sample, true))
            || contains_dangerous_markup_in_text(&decode_utf16_ascii(sample, false))
        {
            return true;
        }
        if let Some(odd_tail) = sample.get(1..)
            && (contains_dangerous_markup_in_text(&decode_utf16_ascii(odd_tail, true))
                || contains_dangerous_markup_in_text(&decode_utf16_ascii(odd_tail, false)))
        {
            return true;
        }
    }
    false
}

fn is_executable_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"MZ")
        || bytes.starts_with(b"\xfe\xed\xfa\xce")
        || bytes.starts_with(b"\xfe\xed\xfa\xcf")
        || bytes.starts_with(b"\xce\xfa\xed\xfe")
        || bytes.starts_with(b"\xcf\xfa\xed\xfe")
        || bytes.starts_with(b"\xca\xfe\xba\xbe")
        || bytes.starts_with(b"\x00asm")
        || bytes.starts_with(b"#!")
}

fn normalize_ascii_lowercase(bytes: &[u8]) -> String {
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let mut out = String::with_capacity(stripped.len());
    for &b in stripped {
        if b.is_ascii() {
            out.push(char::from(b.to_ascii_lowercase()));
        } else {
            out.push('\u{fffd}');
        }
    }
    out
}

fn decode_utf16_ascii(bytes: &[u8], little_endian: bool) -> String {
    let mut out = String::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let [b0, b1] = *pair else {
            continue;
        };
        let (ascii_byte, zero_byte) = if little_endian { (b0, b1) } else { (b1, b0) };
        if zero_byte == 0 && ascii_byte.is_ascii() && ascii_byte != 0 {
            out.push(char::from(ascii_byte.to_ascii_lowercase()));
        } else {
            out.push('\u{fffd}');
        }
    }
    out
}

fn contains_dangerous_markup_in_text(text: &str) -> bool {
    let trimmed = text.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '\u{feff}');
    if trimmed.starts_with("#!") {
        return true;
    }
    let stripped = strip_leading_comments_and_prologs(trimmed);
    DANGEROUS_MARKUP_TOKENS
        .iter()
        .any(|token| trimmed.contains(token) || stripped.contains(token))
}

fn strip_leading_comments_and_prologs(mut s: &str) -> &str {
    loop {
        s = s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '\u{feff}');
        if let Some(rest) = s.strip_prefix("<!--")
            && let Some((_, tail)) = rest.split_once("-->")
        {
            s = tail;
            continue;
        }
        if let Some(rest) = s.strip_prefix("<?xml")
            && let Some((_, tail)) = rest.split_once("?>")
        {
            s = tail;
            continue;
        }
        if let Some(rest) = s.strip_prefix("<!doctype")
            && let Some((_, tail)) = rest.split_once('>')
        {
            s = tail;
            continue;
        }
        break;
    }
    s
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

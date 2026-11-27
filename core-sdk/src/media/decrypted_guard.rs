//! Post-decryption security guard for E2EE media downloads (`media-attachment-review.md` §2.4.3,
//! Wave 5.3 `M3`, `SEC-W53-H02`): rejects dangerous extensions, executables, padded/UTF-16 active
//! HTML/SVG/XML/script payloads (`8 KiB` peek), spoofed raster headers, and Image Decompression
//! Bombs (`1..=8192`, `<= 33_554_432` px) **before** renaming `.part` into the cache directory.

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::media::image_guard::{
    ImageDimensions, ImageGuardScope, ImageTransferDirection, validate_image_dimensions_async,
};
use crate::transport::{CoreErrorCode, TransportError};

/// Header bytes inspected for executable magic, padded active markup, and raster detection (`8 KiB`).
pub const HEADER_PEEK_BYTES: usize = 8_192;
/// Maximum total pixels permitted for a decrypted raster image (`32 MP`, `<= 33_554_432` px).
pub const MAX_DECRYPTED_IMAGE_PIXELS: u64 = 33_554_432;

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

const DANGEROUS_EXTENSIONS: &[&str] = &[
    "exe", "dll", "msi", "msp", "mst", "com", "scr", "pif", "cpl", "sys", "bat", "cmd", "ps1",
    "psm1", "psd1", "vbs", "vbe", "js", "jse", "mjs", "cjs", "wsf", "wsh", "hta", "jar", "jnlp",
    "lnk", "url", "webloc", "desktop", "apk", "xapk", "ipa", "dmg", "pkg", "app", "deb", "rpm",
    "appimage", "sh", "bash", "zsh", "ksh", "csh", "fish", "command", "html", "htm", "xhtml",
    "xht", "shtml", "svg", "svgz", "xml", "xsl", "xslt", "mhtml", "mht", "swf", "reg", "inf",
    "scf", "gadget", "chm", "iso", "img", "vhd", "vhdx",
];

/// Returns `true` when `file_name` has a dangerous active/executable extension (case-insensitive,
/// trimming trailing dots and whitespace).
#[must_use]
pub fn has_dangerous_file_extension(file_name: &str) -> bool {
    let base = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_name)
        .trim()
        .trim_end_matches(['.', ' ', '\t']);
    let Some((_, ext)) = base.rsplit_once('.') else {
        return false;
    };
    let lower = ext.trim().to_ascii_lowercase();
    DANGEROUS_EXTENSIONS.contains(&lower.as_str())
}

/// Validates that `file_name` does not carry a dangerous active/executable extension.
pub fn validate_decrypted_filename(file_name: &str) -> Result<(), TransportError> {
    if has_dangerous_file_extension(file_name) {
        return Err(err(
            CoreErrorCode::InvalidInput,
            "rejected dangerous decrypted file extension",
        ));
    }
    Ok(())
}

/// Validates a freshly decrypted E2EE media file AND its claimed `file_name` **before** finalizing
/// into `media_cache/`.
pub async fn validate_decrypted_file_with_name_async(
    path: PathBuf,
    file_name: &str,
    media_kind: String,
    is_thumbnail: bool,
) -> Result<Option<ImageDimensions>, TransportError> {
    validate_decrypted_filename(file_name)?;
    validate_decrypted_file_async(path, media_kind, is_thumbnail).await
}

/// Validates a freshly decrypted E2EE media file on disk **before** exposing it to the UI:
/// blocks executables and padded/UTF-16 HTML/SVG/XML/script markup (`8 KiB` peek), detects raster
/// images unconditionally from magic bytes regardless of claimed `media_kind`/`mime_type`, and
/// enforces `validate_image_dimensions_async` (`1..=8192`, `<= 33_554_432` px).
pub async fn validate_decrypted_file_async(
    path: PathBuf,
    media_kind: String,
    is_thumbnail: bool,
) -> Result<Option<ImageDimensions>, TransportError> {
    let (header_path, kind_clone) = (path.clone(), media_kind.clone());
    let detected_raster = tokio::task::spawn_blocking(move || {
        validate_decrypted_header_inner(&header_path, &kind_clone, is_thumbnail)
    })
    .await
    .map_err(|e| {
        err(
            CoreErrorCode::Internal,
            format!("decrypted guard task: {e}"),
        )
    })??;

    let scope = if is_thumbnail {
        Some(ImageGuardScope::Thumbnail)
    } else if media_kind.eq_ignore_ascii_case("IMAGE") || detected_raster {
        Some(ImageGuardScope::MainImage)
    } else {
        None
    };
    let Some(s) = scope else {
        return Ok(None);
    };
    let dims = validate_image_dimensions_async(path, s, ImageTransferDirection::Download).await?;
    let total_pixels = u64::from(dims.width).saturating_mul(u64::from(dims.height));
    if total_pixels > MAX_DECRYPTED_IMAGE_PIXELS {
        return Err(TransportError::image_dimensions_exceeded(format!(
            "decrypted image {}x{} ({total_pixels} px) exceeds {MAX_DECRYPTED_IMAGE_PIXELS} px cap",
            dims.width, dims.height
        )));
    }
    Ok(Some(dims))
}

/// Validates decrypted file header bytes synchronously (used inside `spawn_blocking`).
pub fn validate_decrypted_header(
    path: &Path,
    media_kind: &str,
    is_thumbnail: bool,
) -> Result<(), TransportError> {
    let _ = validate_decrypted_header_inner(path, media_kind, is_thumbnail)?;
    Ok(())
}

fn validate_decrypted_header_inner(
    path: &Path,
    media_kind: &str,
    is_thumbnail: bool,
) -> Result<bool, TransportError> {
    let header = read_header_prefix(path)?;
    if contains_dangerous_magic_or_markup(&header) {
        return Err(err(
            CoreErrorCode::InvalidInput,
            "rejected unsafe decrypted content",
        ));
    }
    if is_thumbnail {
        if !is_allowed_thumbnail_magic(&header) {
            return Err(err(
                CoreErrorCode::InvalidInput,
                "thumbnail must be jpeg, png, or webp",
            ));
        }
        return Ok(true);
    }
    let detected_raster = is_detected_raster_image(&header);
    if media_kind.eq_ignore_ascii_case("IMAGE") && !is_allowed_main_image_magic(&header) {
        return Err(err(
            CoreErrorCode::InvalidInput,
            "image must be jpeg, png, webp, or gif",
        ));
    }
    Ok(detected_raster)
}

/// Returns `true` when `bytes` begins with an executable signature or contains active HTML/SVG/XML/
/// script markup (including BOMs, leading whitespace/comments/XML prologs, or UTF-16 encoding
/// within the `8 KiB` peek window).
#[must_use]
pub fn contains_dangerous_magic_or_markup(bytes: &[u8]) -> bool {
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
    let prefix = bytes
        .get(..bytes.len().min(HEADER_PEEK_BYTES))
        .unwrap_or(bytes);
    let utf8_no_bom = prefix.strip_prefix(b"\xef\xbb\xbf").unwrap_or(prefix);
    let lower_utf8 = String::from_utf8_lossy(utf8_no_bom).to_ascii_lowercase();
    if matches_dangerous_markup(&lower_utf8) {
        return true;
    }
    let utf16_no_bom = prefix
        .strip_prefix(&[0xFF, 0xFE])
        .or_else(|| prefix.strip_prefix(&[0xFE, 0xFF]))
        .unwrap_or(prefix);
    if prefix.starts_with(&[0xFF, 0xFE])
        || prefix.starts_with(&[0xFE, 0xFF])
        || utf16_no_bom.contains(&0)
    {
        let nul_stripped: Vec<u8> = utf16_no_bom
            .iter()
            .copied()
            .filter(|&b| b != 0)
            .map(|b| b.to_ascii_lowercase())
            .collect();
        let lower_u16 = String::from_utf8_lossy(&nul_stripped);
        if matches_dangerous_markup(&lower_u16) {
            return true;
        }
    }
    false
}

fn matches_dangerous_markup(lower: &str) -> bool {
    let stripped = strip_leading_markup_padding(lower);
    if DANGEROUS_MARKUP_TOKENS
        .iter()
        .any(|tok| stripped.starts_with(tok) || lower.contains(tok))
    {
        return true;
    }
    false
}

fn strip_leading_markup_padding(input: &str) -> &str {
    let mut s = input;
    loop {
        let trimmed = s.trim_start_matches([' ', '\t', '\r', '\n', '\x0c', '\u{feff}']);
        if let Some(after_comment) = trimmed.strip_prefix("<!--") {
            if let Some(end) = after_comment.find("-->") {
                s = after_comment.get(end + 3..).unwrap_or("");
                continue;
            }
            return trimmed;
        }
        if let Some(after_xml) = trimmed.strip_prefix("<?xml") {
            if let Some(end) = after_xml.find("?>") {
                s = after_xml.get(end + 2..).unwrap_or("");
                continue;
            }
            return trimmed;
        }
        return trimmed;
    }
}

fn read_header_prefix(path: &Path) -> Result<Vec<u8>, TransportError> {
    let mut file =
        File::open(path).map_err(|e| err(CoreErrorCode::InvalidInput, format!("open: {e}")))?;
    let mut buf = vec![0_u8; HEADER_PEEK_BYTES];
    let mut total = 0_usize;
    while total < buf.len() {
        let Some(slice) = buf.get_mut(total..) else {
            break;
        };
        let n = file
            .read(slice)
            .map_err(|e| err(CoreErrorCode::InvalidInput, format!("read: {e}")))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n);
    }
    buf.truncate(total);
    if buf.is_empty() {
        return Err(err(CoreErrorCode::InvalidInput, "decrypted file is empty"));
    }
    Ok(buf)
}

fn is_detected_raster_image(bytes: &[u8]) -> bool {
    is_allowed_main_image_magic(bytes) || image::guess_format(bytes).is_ok()
}

fn is_allowed_thumbnail_magic(bytes: &[u8]) -> bool {
    let is_jpeg = bytes.starts_with(&[0xFF, 0xD8, 0xFF]);
    let is_png = bytes.starts_with(b"\x89PNG\r\n\x1a\n");
    let is_webp = bytes.get(0..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP");
    is_jpeg || is_png || is_webp
}

fn is_allowed_main_image_magic(bytes: &[u8]) -> bool {
    is_allowed_thumbnail_magic(bytes)
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
}

fn err(code: CoreErrorCode, msg: impl Into<String>) -> TransportError {
    TransportError::new(code, msg)
}

#[cfg(test)]
#[path = "decrypted_guard_tests.rs"]
mod tests;

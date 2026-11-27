//! Post-decryption security guard for E2EE media downloads (`media-attachment-review.md` §2.4.3,
//! Wave 5.3 `M3`): rejects executables, active HTML/SVG/script payloads, spoofed raster headers,
//! and Image Decompression Bombs **before** renaming `.plain.part` into the cache directory.

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::media::image_guard::{
    ImageDimensions, ImageGuardScope, ImageTransferDirection, validate_image_dimensions_async,
};
use crate::transport::{CoreErrorCode, TransportError};

const HEADER_PEEK_BYTES: usize = 1_024;
const MARKUP_PEEK_BYTES: usize = 512;

/// Validates a freshly decrypted E2EE media file on disk **before** exposing it to the UI:
/// blocks executables/HTML/SVG/script, checks raster magic bytes for thumbnails (`jpeg/png/webp`)
/// and `IMAGE` (`jpeg/png/webp/gif`), and enforces `validate_image_dimensions_async`.
pub async fn validate_decrypted_file_async(
    path: PathBuf,
    media_kind: String,
    is_thumbnail: bool,
) -> Result<Option<ImageDimensions>, TransportError> {
    let (header_path, kind_clone) = (path.clone(), media_kind.clone());
    tokio::task::spawn_blocking(move || {
        validate_decrypted_header(&header_path, &kind_clone, is_thumbnail)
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
    } else if media_kind.eq_ignore_ascii_case("IMAGE") {
        Some(ImageGuardScope::MainImage)
    } else {
        None
    };
    match scope {
        Some(s) => validate_image_dimensions_async(path, s, ImageTransferDirection::Download)
            .await
            .map(Some),
        None => Ok(None),
    }
}

/// Validates decrypted file header bytes synchronously (used inside `spawn_blocking`).
pub fn validate_decrypted_header(
    path: &Path,
    media_kind: &str,
    is_thumbnail: bool,
) -> Result<(), TransportError> {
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
        return Ok(());
    }
    if media_kind.eq_ignore_ascii_case("IMAGE") && !is_allowed_main_image_magic(&header) {
        return Err(err(
            CoreErrorCode::InvalidInput,
            "image must be jpeg, png, webp, or gif",
        ));
    }
    Ok(())
}

/// Returns `true` when `bytes` begins with an executable signature or active HTML/SVG/script markup.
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
        .get(..bytes.len().min(MARKUP_PEEK_BYTES))
        .unwrap_or(bytes);
    let lower = String::from_utf8_lossy(prefix).to_ascii_lowercase();
    let trimmed = lower.trim_start_matches([' ', '\t', '\r', '\n', '\u{feff}']);
    trimmed.starts_with("<!doctype html")
        || trimmed.starts_with("<html")
        || trimmed.starts_with("<script")
        || trimmed.starts_with("<svg")
        || trimmed.contains("<svg")
        || trimmed.contains("<script")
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

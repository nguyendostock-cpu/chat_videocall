//! EXIF/GPS/XMP/IPTC/COM sanitizer: Orientation baking (`Standard`), GIF block scrubbing
//! (`Standard` & `HD`), and fail-closed container-level metadata stripping preserving only
//! TIFF tag `0x0112` (`HD`) (`ATT-09`, `HRK-W51-04`, `SEC-W52-M01`, Wave 5.2).

use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat};

use crate::transport::{CoreErrorCode, TransportError};

pub use super::container_strip::strip_container_metadata_bytes;
use super::gif_strip::{u16_at, u32_at, usize_at};
pub use super::image_guard::apply_exif_orientation;
use super::image_guard::{
    ImageGuardScope, ImageTransferDirection, is_gif_file, validate_image_dimensions,
};

/// Maximum long-edge dimension in Standard quality mode (`2048 px`).
pub const MAX_STANDARD_IMAGE_EDGE: u32 = 2_048;
/// Default JPEG quality in Standard quality mode (`q = 82`).
pub const STANDARD_JPEG_QUALITY: u8 = 82;

type SanitizedTuple = (u32, u32, u64, &'static str, &'static str, bool, Option<u16>);

/// Output of container-level metadata stripping (`0` pixel re-encode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrippedContainer {
    pub bytes: Vec<u8>,
    pub mime_type: &'static str,
    pub extension: &'static str,
    pub orientation: Option<u16>,
}

/// Output summary of a sanitized image written to `path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedImageOutput {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
    pub mime_type: String,
    pub extension: String,
    pub is_gif: bool,
    pub orientation_preserved: Option<u16>,
}

/// Parses TIFF tag `0x0112` (`Orientation`) from raw EXIF/TIFF bytes (with or without `Exif\0\0`).
#[must_use]
pub fn parse_tiff_orientation(data: &[u8]) -> Option<u16> {
    let tiff = data.strip_prefix(b"Exif\0\0").unwrap_or(data);
    let be = match tiff.get(..2)? {
        b"MM" => true,
        b"II" => false,
        _ => return None,
    };
    (u16_at(tiff, 2, be)? == 42).then_some(())?;
    let ifd0 = usize_at(tiff, 4, be)?;
    for idx in 0..usize::from(u16_at(tiff, ifd0, be)?).min(256) {
        let off = ifd0.checked_add(2)?.checked_add(idx.checked_mul(12)?)?;
        if u16_at(tiff, off, be)? == 0x0112
            && u16_at(tiff, off.checked_add(2)?, be)? == 3
            && u32_at(tiff, off.checked_add(4)?, be)? == 1
            && let Some(o) = u16_at(tiff, off.checked_add(8)?, be).filter(|v| (1..=8).contains(v))
        {
            return Some(o);
        }
    }
    None
}

/// Sanitizes an image file on disk after enforcing [`validate_image_dimensions`] FIRST.
pub fn sanitize_image_file(
    src_path: &Path,
    dest_path: &Path,
    scope: ImageGuardScope,
    preserve_original_quality: bool,
) -> Result<SanitizedImageOutput, TransportError> {
    let dims = validate_image_dimensions(src_path, scope, ImageTransferDirection::Upload)?;
    if let Some(p) = dest_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(p).map_err(|e| io_int(&e))?;
    }
    let max = scope.max_file_bytes();
    let (width, height, size_bytes, mime, ext, is_gif, orientation_preserved) =
        if is_gif_file(src_path) {
            sanitize_gif(src_path, dest_path, max, (dims.width, dims.height))?
        } else if preserve_original_quality {
            sanitize_hd(src_path, dest_path, max, (dims.width, dims.height))?
        } else {
            sanitize_standard(src_path, dest_path, max)?
        };
    Ok(SanitizedImageOutput {
        path: dest_path.to_path_buf(),
        width,
        height,
        size_bytes,
        mime_type: mime.to_owned(),
        extension: ext.to_owned(),
        is_gif,
        orientation_preserved,
    })
}

/// Async wrapper running [`sanitize_image_file`] on `tokio::task::spawn_blocking`.
pub async fn sanitize_image_file_async(
    src_path: PathBuf,
    dest_path: PathBuf,
    scope: ImageGuardScope,
    preserve_original_quality: bool,
) -> Result<SanitizedImageOutput, TransportError> {
    tokio::task::spawn_blocking(move || {
        sanitize_image_file(&src_path, &dest_path, scope, preserve_original_quality)
    })
    .await
    .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("sanitize task: {e}")))?
}

/// Extracts EXIF Orientation (`0x0112`, values `1..=8`) from a JPEG, PNG, or WebP file.
#[must_use]
pub fn read_file_exif_orientation(path: &Path) -> Option<u16> {
    strip_container_metadata_bytes(&fs::read(path).ok()?)
        .ok()?
        .orientation
}

fn sanitize_gif(
    src: &Path,
    dest: &Path,
    max: u64,
    (w, h): (u32, u32),
) -> Result<SanitizedTuple, TransportError> {
    let s = strip_container_metadata_bytes(&fs::read(src).map_err(|e| io_inv(&e))?)?;
    let sz = u64::try_from(s.bytes.len()).unwrap_or(u64::MAX);
    if sz > max {
        return Err(too_large("GIF image exceeds limit"));
    }
    fs::write(dest, &s.bytes).map_err(|e| io_int(&e))?;
    Ok((w, h, sz, s.mime_type, s.extension, true, None))
}

fn sanitize_standard(src: &Path, dest: &Path, max: u64) -> Result<SanitizedTuple, TransportError> {
    const E: u32 = MAX_STANDARD_IMAGE_EDGE;
    let orient = read_file_exif_orientation(src).unwrap_or(1);
    let decoded = image::ImageReader::open(src)
        .map_err(|e| io_inv(&e))?
        .with_guessed_format()
        .map_err(|e| io_inv(&e))?
        .decode()
        .map_err(|e| bad(&format!("decode: {e}")))?;
    let up = apply_exif_orientation(decoded, orient);
    let img = if up.width() > E || up.height() > E {
        up.resize(E, E, FilterType::Triangle)
    } else {
        up
    };
    let (mime, ext, sz) = if img.color().has_alpha() {
        img.to_rgba8()
            .save_with_format(dest, ImageFormat::Png)
            .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("png: {e}")))?;
        ("image/png", "png", check_size(dest, max)?)
    } else {
        ("image/jpeg", "jpg", encode_jpeg(&img, dest, max)?)
    };
    Ok((img.width(), img.height(), sz, mime, ext, false, None))
}

fn sanitize_hd(
    src: &Path,
    dest: &Path,
    max: u64,
    (w, h): (u32, u32),
) -> Result<SanitizedTuple, TransportError> {
    let s = strip_container_metadata_bytes(&fs::read(src).map_err(|e| io_inv(&e))?)?;
    let sz = u64::try_from(s.bytes.len()).unwrap_or(u64::MAX);
    if sz > max {
        return Err(too_large("HD image exceeds limit"));
    }
    fs::write(dest, &s.bytes).map_err(|e| io_int(&e))?;
    Ok((w, h, sz, s.mime_type, s.extension, false, s.orientation))
}

fn encode_jpeg(img: &DynamicImage, dest: &Path, max: u64) -> Result<u64, TransportError> {
    let rgb = img.to_rgb8();
    for q in [STANDARD_JPEG_QUALITY, 72, 60] {
        let mut w = BufWriter::new(fs::File::create(dest).map_err(|e| io_int(&e))?);
        JpegEncoder::new_with_quality(&mut w, q)
            .encode_image(&rgb)
            .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("jpg: {e}")))?;
        drop(w);
        if let Ok(sz) = check_size(dest, max) {
            return Ok(sz);
        }
    }
    Err(too_large("encoded jpeg exceeds limit"))
}

fn check_size(path: &Path, max: u64) -> Result<u64, TransportError> {
    let sz = fs::metadata(path).map_err(|e| io_int(&e))?.len();
    if sz <= max {
        return Ok(sz);
    }
    let _ = fs::remove_file(path);
    Err(too_large("encoded image exceeds cap"))
}

fn bad(msg: &str) -> TransportError {
    TransportError::new(CoreErrorCode::InvalidInput, msg)
}

fn too_large(msg: &str) -> TransportError {
    TransportError::new(CoreErrorCode::PayloadTooLarge, msg)
}

fn io_inv(e: &std::io::Error) -> TransportError {
    TransportError::new(CoreErrorCode::InvalidInput, format!("image I/O: {e}"))
}

fn io_int(e: &std::io::Error) -> TransportError {
    TransportError::new(CoreErrorCode::Internal, format!("sanitize I/O: {e}"))
}

#[cfg(test)]
#[path = "exif_sanitize_tests.rs"]
mod tests;

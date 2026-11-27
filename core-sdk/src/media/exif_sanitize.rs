//! EXIF/GPS/XMP/IPTC/COM sanitizer: Orientation baking (`Standard`) and container-level metadata
//! stripping preserving only TIFF tag `0x0112` (`HD`) (`ATT-09`, `HRK-W51-04`, Wave 5.2).

use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat};

use crate::transport::{CoreErrorCode, TransportError};

pub use super::image_guard::apply_exif_orientation;
use super::image_guard::{
    ImageGuardScope, ImageTransferDirection, is_gif_file, validate_image_dimensions,
};

/// Maximum long-edge dimension in Standard quality mode (`2048 px`).
pub const MAX_STANDARD_IMAGE_EDGE: u32 = 2_048;
/// Default JPEG quality in Standard quality mode (`q = 82`).
pub const STANDARD_JPEG_QUALITY: u8 = 82;

const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const DROP_PNG: &[&[u8]] = &[b"eXIf", b"tEXt", b"zTXt", b"iTXt", b"tIME", b"dSIG"];

type WebpChunk = ([u8; 4], Vec<u8>);
type SanitizedTuple = (u32, u32, u64, &'static str, &'static str, bool, Option<u16>);

/// Output of container-level HD metadata stripping (`0` pixel re-encode).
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
            let sz = fs::copy(src_path, dest_path).map_err(|e| io_int(&e))?;
            (dims.width, dims.height, sz, "image/gif", "gif", true, None)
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
            && u16_at(tiff, off + 2, be)? == 3
            && u32_at(tiff, off + 4, be)? == 1
            && let Some(orient) = u16_at(tiff, off + 8, be).filter(|v| (1..=8).contains(v))
        {
            return Some(orient);
        }
    }
    None
}

/// Strips EXIF/GPS/XMP/IPTC/COM at container level (JPEG/PNG/WebP) without pixel re-encode,
/// emitting ONLY minimal `0x0112` Orientation when source had `Orientation` in `2..=8`.
pub fn strip_container_metadata_bytes(bytes: &[u8]) -> Result<StrippedContainer, TransportError> {
    let ((bytes, orientation), mime_type, extension) = if bytes.starts_with(&[0xFF, 0xD8]) {
        (strip_jpeg_metadata(bytes)?, "image/jpeg", "jpg")
    } else if bytes.starts_with(&PNG_SIG) {
        (strip_png_metadata(bytes)?, "image/png", "png")
    } else if bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        (strip_webp_metadata(bytes)?, "image/webp", "webp")
    } else {
        return Err(bad("unsupported image container for HD strip"));
    };
    Ok(StrippedContainer {
        bytes,
        mime_type,
        extension,
        orientation,
    })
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

fn strip_jpeg_metadata(bytes: &[u8]) -> Result<(Vec<u8>, Option<u16>), TransportError> {
    let (mut kept, mut pos, mut orient) = (Vec::with_capacity(bytes.len()), 2_usize, None);
    while let Some(&b) = bytes.get(pos) {
        if b != 0xFF {
            return Err(bad("malformed JPEG marker stream"));
        }
        while bytes.get(pos) == Some(&0xFF) {
            pos += 1;
        }
        let Some(&marker) = bytes.get(pos) else { break };
        pos += 1;
        if marker == 0xD9 || marker == 0xDA {
            kept.extend_from_slice(&[0xFF, marker]);
            if marker == 0xDA {
                kept.extend_from_slice(bytes.get(pos..).unwrap_or_default());
            }
            break;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            kept.extend_from_slice(&[0xFF, marker]);
            continue;
        }
        let len: usize = req(u16_at(bytes, pos, true).filter(|&l| l >= 2), "jpg len")?.into();
        let end = req(pos.checked_add(len), "jpg ovf")?;
        let seg = req(bytes.get(pos..end), "jpg trunc")?;
        if marker == 0xE1
            && orient.is_none()
            && let Some(p) = seg.get(2..).filter(|p| p.starts_with(b"Exif\0\0"))
        {
            orient = parse_tiff_orientation(p);
        }
        if !(0xE1..=0xEF).contains(&marker) && marker != 0xFE {
            kept.extend_from_slice(&[0xFF, marker]);
            kept.extend_from_slice(seg);
        }
        pos = end;
    }
    let preserved = orient.filter(|o| (2..=8).contains(o));
    let mut out = vec![0xFF, 0xD8];
    if let Some(o) = preserved {
        out.extend_from_slice(&[0xFF, 0xE1, 0x00, 34]);
        out.extend_from_slice(b"Exif\0\0");
        out.extend_from_slice(&min_tiff_orient(o));
    }
    out.extend_from_slice(&kept);
    Ok((out, preserved))
}

fn strip_png_metadata(b: &[u8]) -> Result<(Vec<u8>, Option<u16>), TransportError> {
    let (mut chunks, mut pos, mut orient) = (Vec::new(), 8_usize, None);
    while pos < b.len() {
        let len = req(usize_at(b, pos, true), "png len")?;
        let end = req(pos.checked_add(len.saturating_add(12)), "png ovf")?;
        let c = req(b.get(pos..end), "png trunc")?;
        let ct = req(c.get(4..8), "png type")?;
        let data = req(c.get(8..8 + len), "png body")?;
        if ct == b"eXIf" && orient.is_none() {
            orient = parse_tiff_orientation(data);
        }
        if !DROP_PNG.contains(&ct) {
            chunks.push(c);
        }
        pos = end;
    }
    let preserved = orient.filter(|o| (2..=8).contains(o));
    let mut out = PNG_SIG.to_vec();
    for (idx, c) in chunks.into_iter().enumerate() {
        out.extend_from_slice(c);
        if idx == 0
            && let Some(o) = preserved
        {
            out.extend_from_slice(&min_png_exif(o));
        }
    }
    Ok((out, preserved))
}

fn strip_webp_metadata(bytes: &[u8]) -> Result<(Vec<u8>, Option<u16>), TransportError> {
    let (mut chunks, orientation) = parse_webp_chunks(bytes)?;
    let preserved = orientation.filter(|o| (2..=8).contains(o));
    for (fourcc, data) in &mut chunks {
        if fourcc == b"VP8X"
            && let Some(flags) = data.first_mut()
        {
            *flags = (*flags & !0x0C) | if preserved.is_some() { 0x08 } else { 0x00 };
        }
    }
    if let Some(o) = preserved {
        chunks.push((*b"EXIF", min_tiff_orient(o).to_vec()));
    }
    let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
    for (fourcc, data) in chunks {
        let len = req(u32::try_from(data.len()).ok(), "webp > u32")?;
        out.extend_from_slice(&fourcc);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&data);
        if data.len() & 1 == 1 {
            out.push(0);
        }
    }
    let riff = req(u32::try_from(out.len().saturating_sub(8)).ok(), "webp")?;
    if let Some(slot) = out.get_mut(4..8) {
        slot.copy_from_slice(&riff.to_le_bytes());
    }
    Ok((out, preserved))
}

fn parse_webp_chunks(b: &[u8]) -> Result<(Vec<WebpChunk>, Option<u16>), TransportError> {
    let (mut chunks, mut pos, mut orient) = (Vec::new(), 12_usize, None);
    while pos < b.len() {
        let h = req(b.get(pos..pos + 8), "webp hdr")?;
        let cc: [u8; 4] = req(h.get(..4).and_then(|s| s.try_into().ok()), "webp 4cc")?;
        let clen = req(usize_at(h, 4, false), "webp len")?;
        let end = req((pos + 8).checked_add(clen), "webp ovf")?;
        let data = req(b.get(pos + 8..end), "webp trunc")?;
        if &cc == b"EXIF" && orient.is_none() {
            orient = parse_tiff_orientation(data);
        }
        if &cc != b"EXIF" && &cc != b"XMP " {
            chunks.push((cc, data.to_vec()));
        }
        pos = end.saturating_add(clen & 1).min(b.len());
    }
    Ok((chunks, orient))
}

fn min_tiff_orient(o: u16) -> [u8; 26] {
    let [hi, lo] = o.to_be_bytes();
    [
        b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 1, 0x12, 0, 3, 0, 0, 0, 1, hi, lo, 0, 0, 0, 0, 0, 0,
    ]
}

fn min_png_exif(o: u16) -> Vec<u8> {
    let mut b = b"eXIf".to_vec();
    b.extend_from_slice(&min_tiff_orient(o));
    let mut out = 26_u32.to_be_bytes().to_vec();
    out.extend_from_slice(&b);
    out.extend_from_slice(&crc32_ieee(&b).to_be_bytes());
    out
}

fn crc32_ieee(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |mut c, &b| {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 * (c & 1));
        }
        c
    })
}

fn u16_at(d: &[u8], o: usize, be: bool) -> Option<u16> {
    let v = u16::from_be_bytes(d.get(o..o.checked_add(2)?)?.try_into().ok()?);
    Some(if be { v } else { v.swap_bytes() })
}

fn u32_at(d: &[u8], o: usize, be: bool) -> Option<u32> {
    let v = u32::from_be_bytes(d.get(o..o.checked_add(4)?)?.try_into().ok()?);
    Some(if be { v } else { v.swap_bytes() })
}

fn usize_at(d: &[u8], o: usize, be: bool) -> Option<usize> {
    usize::try_from(u32_at(d, o, be)?).ok()
}

fn req<T>(v: Option<T>, msg: &str) -> Result<T, TransportError> {
    v.ok_or_else(|| bad(msg))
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

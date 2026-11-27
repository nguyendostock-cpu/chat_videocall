//! 2-way Image Decompression Bomb Guard, 10-byte GIF header parser, and safe thumbnail generator
//! (`WP-07`, `HRK-G2-01`, `US-012`, Wave 5.2 `M2`).

use std::fs;
use std::io::{BufWriter, Read as _};
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use tracing::warn;

use crate::transport::{CoreErrorCode, TransportError};

use super::exif_sanitize::read_file_exif_orientation;

/// Maximum permitted width for main raster images (`HRK-G2-01`).
pub const MAX_IMAGE_WIDTH: u32 = 8_192;
/// Maximum permitted height for main raster images (`HRK-G2-01`).
pub const MAX_IMAGE_HEIGHT: u32 = 8_192;
/// Maximum permitted width for image thumbnails (`HRK-G2-01`).
pub const MAX_THUMBNAIL_WIDTH: u32 = 1_024;
/// Maximum permitted height for image thumbnails (`HRK-G2-01`).
pub const MAX_THUMBNAIL_HEIGHT: u32 = 1_024;
/// Maximum permitted thumbnail file size on disk (`512 KiB`, `HRK-G2-01`).
pub const MAX_THUMBNAIL_BYTES: u64 = 524_288;
/// Maximum permitted attachment file size (`25 MiB`, `US-012`).
pub const MAX_MEDIA_FILE_BYTES: u64 = 26_214_400;
/// Maximum permitted avatar image file size (`5 MiB`, `api-design.md` §3.2 E).
pub const MAX_AVATAR_FILE_BYTES: u64 = 5_242_880;

/// Dimension & size policy scope enforced by the image bomb guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageGuardScope {
    /// Full attachment image (`<= 8192 x 8192 px`, `<= 25 MiB`; `.gif` allowed without thumbnail).
    MainImage,
    /// User or group avatar image (`<= 8192 x 8192 px`, `<= 5 MiB`; `.gif` rejected).
    Avatar,
    /// Thumbnail preview (`<= 1024 x 1024 px` and `<= 512 KiB`; `.gif` rejected).
    Thumbnail,
}

impl ImageGuardScope {
    /// Maximum `(width, height)` allowed for this scope.
    #[must_use]
    pub const fn max_dimensions(self) -> (u32, u32) {
        match self {
            Self::MainImage | Self::Avatar => (MAX_IMAGE_WIDTH, MAX_IMAGE_HEIGHT),
            Self::Thumbnail => (MAX_THUMBNAIL_WIDTH, MAX_THUMBNAIL_HEIGHT),
        }
    }

    /// Maximum file size in bytes allowed for this scope.
    #[must_use]
    pub const fn max_file_bytes(self) -> u64 {
        match self {
            Self::MainImage => MAX_MEDIA_FILE_BYTES,
            Self::Avatar => MAX_AVATAR_FILE_BYTES,
            Self::Thumbnail => MAX_THUMBNAIL_BYTES,
        }
    }

    /// Whether animated/static `.gif` headers are permitted in this scope.
    #[must_use]
    pub const fn allows_gif(self) -> bool {
        matches!(self, Self::MainImage)
    }
}

/// Direction of transfer being validated (enforced symmetrically on both Upload & Download).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageTransferDirection {
    Upload,
    Download,
}

impl ImageTransferDirection {
    #[must_use]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
        }
    }
}

/// Verified raster image pixel dimensions read purely from file headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

/// Output metadata of a safely generated thumbnail written to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedThumbnail {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
}

/// Parses `(width, height)` from a 10-byte `GIF87a` / `GIF89a` header (`0` extra crates).
#[must_use]
pub fn parse_gif_header_dimensions(header: &[u8]) -> Option<(u32, u32)> {
    let magic = header.get(..6)?;
    if magic != b"GIF87a" && magic != b"GIF89a" {
        return None;
    }
    let width = u32::from(u16::from_le_bytes([*header.get(6)?, *header.get(7)?]));
    let height = u32::from(u16::from_le_bytes([*header.get(8)?, *header.get(9)?]));
    Some((width, height))
}

/// Returns `true` if `mime` is `image/gif`.
#[must_use]
pub fn is_gif_mime(mime: &str) -> bool {
    mime.split(';')
        .next()
        .map_or("", str::trim)
        .eq_ignore_ascii_case("image/gif")
}

/// Returns `true` if `path` has a `.gif` extension.
#[must_use]
pub fn is_gif_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"))
}

/// Returns `true` if `path` starts with a `GIF87a` or `GIF89a` magic header.
#[must_use]
pub fn is_gif_file(path: &Path) -> bool {
    read_gif_header_bytes(path)
        .ok()
        .flatten()
        .and_then(|hdr| parse_gif_header_dimensions(&hdr))
        .is_some()
}

/// Returns `true` if `mime` is a supported raster image format (`jpeg`, `png`, `webp`, `gif`).
#[must_use]
pub fn is_raster_image_mime(mime: &str) -> bool {
    let base = mime.split(';').next().map_or("", str::trim);
    base.eq_ignore_ascii_case("image/jpeg")
        || base.eq_ignore_ascii_case("image/jpg")
        || base.eq_ignore_ascii_case("image/png")
        || base.eq_ignore_ascii_case("image/webp")
        || base.eq_ignore_ascii_case("image/gif")
}

/// Returns `true` if `path` has a raster image file extension (`jpg`, `jpeg`, `png`, `webp`, `gif`).
#[must_use]
pub fn is_raster_image_extension(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        e.eq_ignore_ascii_case("jpg")
            || e.eq_ignore_ascii_case("jpeg")
            || e.eq_ignore_ascii_case("png")
            || e.eq_ignore_ascii_case("webp")
            || e.eq_ignore_ascii_case("gif")
    })
}

/// Inspects image headers (pure-Rust 10-byte GIF parser or `image::ImageReader::into_dimensions`)
/// **without allocating a pixel bitmap** and rejects decompression bombs on Upload & Download.
pub fn validate_image_dimensions(
    path: &Path,
    scope: ImageGuardScope,
    direction: ImageTransferDirection,
) -> Result<ImageDimensions, TransportError> {
    check_file_size_bounds(path, scope)?;
    let (width, height) = read_header_dimensions(path, scope, direction)?;
    let (max_w, max_h) = scope.max_dimensions();

    if width == 0 || height == 0 {
        return Err(err(
            CoreErrorCode::InvalidInput,
            "image dimensions must be non-zero",
        ));
    }
    if width > max_w || height > max_h {
        warn!(
            target: "core_sdk::media::image_guard",
            direction = direction.as_str(),
            scope = ?scope,
            width,
            height,
            max_w,
            max_h,
            "rejected image exceeding safe dimension bounds before decode"
        );
        return Err(TransportError::image_dimensions_exceeded(format!(
            "{} image {width}x{height} exceeds limit {max_w}x{max_h}",
            direction.as_str()
        )));
    }
    Ok(ImageDimensions { width, height })
}

/// Async wrapper running [`validate_image_dimensions`] on `tokio::task::spawn_blocking`.
pub async fn validate_image_dimensions_async(
    path: PathBuf,
    scope: ImageGuardScope,
    direction: ImageTransferDirection,
) -> Result<ImageDimensions, TransportError> {
    tokio::task::spawn_blocking(move || validate_image_dimensions(&path, scope, direction))
        .await
        .map_err(|e| err(CoreErrorCode::Internal, format!("image guard task: {e}")))?
}

/// Generates a safe JPEG thumbnail (`<= 1024 x 1024 px`, `<= 512 KiB`) from `src_path`.
/// Validates `src_path` BEFORE decode and rejects `.gif` inputs.
pub fn generate_safe_thumbnail(
    src_path: &Path,
    dest_path: &Path,
    max_edge: u32,
) -> Result<GeneratedThumbnail, TransportError> {
    let _dims = validate_image_dimensions(
        src_path,
        ImageGuardScope::MainImage,
        ImageTransferDirection::Upload,
    )?;
    if is_gif_file(src_path) {
        return Err(err(
            CoreErrorCode::InvalidInput,
            "thumbnails are not generated for GIF images",
        ));
    }
    let clamped = max_edge.clamp(64, MAX_THUMBNAIL_WIDTH.min(MAX_THUMBNAIL_HEIGHT));
    let orient = read_file_exif_orientation(src_path).unwrap_or(1);
    let decoded = image::open(src_path)
        .map_err(|e| err(CoreErrorCode::InvalidInput, format!("decode source: {e}")))?;
    let rgb = apply_exif_orientation(decoded, orient)
        .resize(clamped, clamped, FilterType::Triangle)
        .to_rgb8();
    let (thumb_w, thumb_h) = (rgb.width(), rgb.height());

    ensure_parent_dir(dest_path)?;
    let final_size = encode_bounded_jpeg(&rgb, dest_path)?;
    let verified = validate_image_dimensions(
        dest_path,
        ImageGuardScope::Thumbnail,
        ImageTransferDirection::Upload,
    )?;

    Ok(GeneratedThumbnail {
        path: dest_path.to_path_buf(),
        width: verified.width.min(thumb_w),
        height: verified.height.min(thumb_h),
        size_bytes: final_size,
    })
}

/// Async wrapper running [`generate_safe_thumbnail`] on `tokio::task::spawn_blocking`.
pub async fn generate_safe_thumbnail_async(
    src_path: PathBuf,
    dest_path: PathBuf,
    max_edge: u32,
) -> Result<GeneratedThumbnail, TransportError> {
    tokio::task::spawn_blocking(move || generate_safe_thumbnail(&src_path, &dest_path, max_edge))
        .await
        .map_err(|e| err(CoreErrorCode::Internal, format!("thumbnail task: {e}")))?
}

fn check_file_size_bounds(path: &Path, scope: ImageGuardScope) -> Result<(), TransportError> {
    let file_size = fs::metadata(path)
        .map_err(|e| err(CoreErrorCode::InvalidInput, format!("stat image: {e}")))?
        .len();
    if file_size == 0 {
        return Err(err(CoreErrorCode::InvalidInput, "image file is empty"));
    }
    let max_bytes = scope.max_file_bytes();
    if file_size > max_bytes {
        return Err(err(
            CoreErrorCode::PayloadTooLarge,
            format!("image file size {file_size} exceeds limit {max_bytes} bytes"),
        ));
    }
    Ok(())
}

fn read_gif_header_bytes(path: &Path) -> Result<Option<[u8; 10]>, TransportError> {
    let mut file = fs::File::open(path)
        .map_err(|e| err(CoreErrorCode::InvalidInput, format!("open image: {e}")))?;
    let mut buf = [0_u8; 10];
    let mut total = 0_usize;
    while total < buf.len() {
        let Some(slice) = buf.get_mut(total..) else {
            break;
        };
        let n = file
            .read(slice)
            .map_err(|e| err(CoreErrorCode::InvalidInput, format!("read header: {e}")))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n);
    }
    Ok((total == 10).then_some(buf))
}

fn read_header_dimensions(
    path: &Path,
    scope: ImageGuardScope,
    direction: ImageTransferDirection,
) -> Result<(u32, u32), TransportError> {
    if let Some(hdr) = read_gif_header_bytes(path)?
        && let Some(gif_dims) = parse_gif_header_dimensions(&hdr)
    {
        if !scope.allows_gif() {
            return Err(err(
                CoreErrorCode::InvalidInput,
                format!("GIF images are not allowed for {scope:?}"),
            ));
        }
        return Ok(gif_dims);
    }
    let reader = image::ImageReader::open(path)
        .map_err(|e| err(CoreErrorCode::InvalidInput, format!("open image: {e}")))?
        .with_guessed_format()
        .map_err(|e| err(CoreErrorCode::InvalidInput, format!("detect format: {e}")))?;

    reader.into_dimensions().map_err(|e| match e {
        image::ImageError::Limits(limit) => TransportError::image_dimensions_exceeded(format!(
            "{} image rejected by decoder limits: {limit}",
            direction.as_str()
        )),
        other => err(
            CoreErrorCode::InvalidInput,
            format!("invalid or unsupported image header: {other}"),
        ),
    })
}

fn ensure_parent_dir(dest_path: &Path) -> Result<(), TransportError> {
    if let Some(parent) = dest_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| err(CoreErrorCode::Internal, format!("mkdir thumb dir: {e}")))?;
    }
    Ok(())
}

fn encode_bounded_jpeg(rgb: &image::RgbImage, dest_path: &Path) -> Result<u64, TransportError> {
    let mut final_size = 0_u64;
    for quality in [82_u8, 68_u8, 52_u8, 38_u8] {
        let file = fs::File::create(dest_path)
            .map_err(|e| err(CoreErrorCode::Internal, format!("create thumb: {e}")))?;
        let mut writer = BufWriter::new(file);
        JpegEncoder::new_with_quality(&mut writer, quality)
            .encode_image(rgb)
            .map_err(|e| err(CoreErrorCode::Internal, format!("encode thumb: {e}")))?;
        drop(writer);
        final_size = fs::metadata(dest_path)
            .map_err(|e| err(CoreErrorCode::Internal, format!("stat thumb: {e}")))?
            .len();
        if final_size <= MAX_THUMBNAIL_BYTES {
            return Ok(final_size);
        }
    }
    let _ = fs::remove_file(dest_path);
    Err(err(
        CoreErrorCode::PayloadTooLarge,
        format!("generated thumbnail ({final_size} bytes) exceeds {MAX_THUMBNAIL_BYTES} bytes"),
    ))
}

/// Applies EXIF Orientation (`1..=8`) directly to decoded pixels.
#[must_use]
pub fn apply_exif_orientation(img: image::DynamicImage, orientation: u16) -> image::DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn err(code: CoreErrorCode, msg: impl Into<String>) -> TransportError {
    TransportError::new(code, msg)
}

#[cfg(test)]
#[path = "image_guard_tests.rs"]
pub(crate) mod tests;

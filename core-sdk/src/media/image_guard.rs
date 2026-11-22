//! 2-way Image Decompression Bomb Guard & safe thumbnail generator (`WP-07`, `HRK-G2-01`, `US-012`).
//!
//! Enforces strict header-only dimension inspection via `image::image_dimensions()` BEFORE any
//! bitmap decode/allocation on **both Upload and Download**:
//! - Main images: `<= 8192 x 8192 px`, file size `<= 25 MiB`
//! - Thumbnails: `<= 1024 x 1024 px`, file size `<= 512 KiB`

use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use tracing::warn;

use crate::transport::{CoreErrorCode, TransportError};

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
    /// Full attachment or avatar image (`<= 8192 x 8192 px`).
    MainImage,
    /// Thumbnail preview (`<= 1024 x 1024 px` and `<= 512 KiB`).
    Thumbnail,
}

impl ImageGuardScope {
    /// Maximum `(width, height)` allowed for this scope.
    #[must_use]
    pub const fn max_dimensions(self) -> (u32, u32) {
        match self {
            Self::MainImage => (MAX_IMAGE_WIDTH, MAX_IMAGE_HEIGHT),
            Self::Thumbnail => (MAX_THUMBNAIL_WIDTH, MAX_THUMBNAIL_HEIGHT),
        }
    }

    /// Maximum file size in bytes allowed for this scope.
    #[must_use]
    pub const fn max_file_bytes(self) -> u64 {
        match self {
            Self::MainImage => MAX_MEDIA_FILE_BYTES,
            Self::Thumbnail => MAX_THUMBNAIL_BYTES,
        }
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

/// Returns `true` if `mime` is one of the safe raster image formats (`jpeg`, `png`, `webp`).
#[must_use]
pub fn is_raster_image_mime(mime: &str) -> bool {
    let base = mime.split(';').next().map_or("", str::trim);
    base.eq_ignore_ascii_case("image/jpeg")
        || base.eq_ignore_ascii_case("image/jpg")
        || base.eq_ignore_ascii_case("image/png")
        || base.eq_ignore_ascii_case("image/webp")
}

/// Returns `true` if `path` has a raster image file extension (`jpg`, `jpeg`, `png`, `webp`).
#[must_use]
pub fn is_raster_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("jpg")
                || ext.eq_ignore_ascii_case("jpeg")
                || ext.eq_ignore_ascii_case("png")
                || ext.eq_ignore_ascii_case("webp")
        })
}

/// Inspects image headers via `image::ImageReader::into_dimensions()` **without allocating a pixel
/// bitmap** and rejects decompression bombs on both Upload and Download (`HRK-G2-01`).
pub fn validate_image_dimensions(
    path: &Path,
    scope: ImageGuardScope,
    direction: ImageTransferDirection,
) -> Result<ImageDimensions, TransportError> {
    check_file_size_bounds(path, scope)?;
    let (width, height) = read_header_dimensions(path, direction)?;
    let (max_w, max_h) = scope.max_dimensions();

    if width == 0 || height == 0 {
        return Err(TransportError::new(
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
            "{} image {}x{} exceeds limit {}x{}",
            direction.as_str(),
            width,
            height,
            max_w,
            max_h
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
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("image guard blocking task failed: {err}"),
            )
        })?
}

/// Generates a safe JPEG thumbnail (`<= 1024 x 1024 px` and `<= 512 KiB`) from `src_path`.
///
/// Always validates `src_path` via [`validate_image_dimensions`] **before** calling `image::open`
/// so decompression bombs are rejected prior to bitmap allocation.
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
    let clamped_edge = max_edge.clamp(64, MAX_THUMBNAIL_WIDTH.min(MAX_THUMBNAIL_HEIGHT));

    let decoded = image::open(src_path).map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("failed to decode source image: {err}"),
        )
    })?;
    let rgb = decoded
        .resize(clamped_edge, clamped_edge, FilterType::Triangle)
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
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("thumbnail blocking task failed: {err}"),
            )
        })?
}

fn check_file_size_bounds(path: &Path, scope: ImageGuardScope) -> Result<(), TransportError> {
    let meta = fs::metadata(path).map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("cannot read image metadata: {err}"),
        )
    })?;
    let file_size = meta.len();
    if file_size == 0 {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "image file is empty",
        ));
    }
    let max_bytes = scope.max_file_bytes();
    if file_size > max_bytes {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!("image file size {file_size} exceeds limit {max_bytes} bytes"),
        ));
    }
    Ok(())
}

fn read_header_dimensions(
    path: &Path,
    direction: ImageTransferDirection,
) -> Result<(u32, u32), TransportError> {
    let reader = image::ImageReader::open(path)
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("cannot open image file: {err}"),
            )
        })?
        .with_guessed_format()
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("cannot detect image format from header: {err}"),
            )
        })?;

    reader.into_dimensions().map_err(|err| match err {
        image::ImageError::Limits(limit_err) => TransportError::image_dimensions_exceeded(format!(
            "{} image rejected by decoder limits: {limit_err}",
            direction.as_str()
        )),
        other => TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("invalid or unsupported image header: {other}"),
        ),
    })
}

fn ensure_parent_dir(dest_path: &Path) -> Result<(), TransportError> {
    if let Some(parent) = dest_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to create thumbnail directory: {err}"),
            )
        })?;
    }
    Ok(())
}

fn encode_bounded_jpeg(rgb: &image::RgbImage, dest_path: &Path) -> Result<u64, TransportError> {
    let mut final_size = 0_u64;
    for quality in [82_u8, 68_u8, 52_u8, 38_u8] {
        let file = fs::File::create(dest_path).map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to create thumbnail file: {err}"),
            )
        })?;
        let mut writer = BufWriter::new(file);
        let mut encoder = JpegEncoder::new_with_quality(&mut writer, quality);
        encoder.encode_image(rgb).map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to encode thumbnail jpeg: {err}"),
            )
        })?;
        drop(writer);

        final_size = fs::metadata(dest_path)
            .map_err(|err| {
                TransportError::new(
                    CoreErrorCode::Internal,
                    format!("failed to stat thumbnail: {err}"),
                )
            })?
            .len();
        if final_size <= MAX_THUMBNAIL_BYTES {
            return Ok(final_size);
        }
    }

    let _ = fs::remove_file(dest_path);
    Err(TransportError::new(
        CoreErrorCode::PayloadTooLarge,
        format!("generated thumbnail ({final_size} bytes) exceeds {MAX_THUMBNAIL_BYTES} bytes"),
    ))
}

#[cfg(test)]
#[path = "image_guard_tests.rs"]
pub(crate) mod tests;

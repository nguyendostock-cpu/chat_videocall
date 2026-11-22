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

/// Inspects image headers via `image::image_dimensions()` **without allocating a pixel bitmap**
/// and rejects decompression bombs on both Upload and Download (`HRK-G2-01`).
pub fn validate_image_dimensions(
    path: &Path,
    scope: ImageGuardScope,
    direction: ImageTransferDirection,
) -> Result<ImageDimensions, TransportError> {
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

    let (width, height) = reader.into_dimensions().map_err(|err| match err {
        image::ImageError::Limits(limit_err) => TransportError::image_dimensions_exceeded(format!(
            "{} image rejected by decoder limits: {limit_err}",
            direction.as_str()
        )),
        other => TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("invalid or unsupported image header: {other}"),
        ),
    })?;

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
    let resized = decoded.resize(clamped_edge, clamped_edge, FilterType::Triangle);
    let rgb = resized.to_rgb8();
    let thumb_w = rgb.width();
    let thumb_h = rgb.height();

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
        encoder.encode_image(&rgb).map_err(|err| {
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
            break;
        }
    }

    if final_size > MAX_THUMBNAIL_BYTES {
        let _ = fs::remove_file(dest_path);
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!("generated thumbnail ({final_size} bytes) exceeds {MAX_THUMBNAIL_BYTES} bytes"),
        ));
    }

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

#[cfg(test)]
pub(crate) mod test_helpers {
    use std::fs;
    use std::path::Path;

    /// Writes a minimal valid PNG signature + `IHDR` chunk claiming arbitrary `(width, height)`
    /// in ~33 bytes so tests can verify header-only bomb rejection without allocating gigabytes.
    pub(crate) fn write_synthetic_png_header(path: &Path, width: u32, height: u32) {
        let mut bytes = Vec::with_capacity(45);
        // PNG magic signature
        bytes.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        // IHDR chunk length = 13
        bytes.extend_from_slice(&13_u32.to_be_bytes());
        let mut ihdr = Vec::with_capacity(17);
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.push(8); // bit depth
        ihdr.push(2); // color type: RGB
        ihdr.push(0); // compression
        ihdr.push(0); // filter
        ihdr.push(0); // interlace
        let crc = crc32_ieee(&ihdr);
        bytes.extend_from_slice(&ihdr);
        bytes.extend_from_slice(&crc.to_be_bytes());
        // Minimal valid IDAT chunk so `png::Decoder::read_info()` stops at header boundary
        // without decoding pixel scanlines.
        let idat_payload = [
            0x78_u8, 0x01, 0x01, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x01,
        ];
        bytes.extend_from_slice(&11_u32.to_be_bytes());
        let mut idat = Vec::with_capacity(4 + idat_payload.len());
        idat.extend_from_slice(b"IDAT");
        idat.extend_from_slice(&idat_payload);
        let idat_crc = crc32_ieee(&idat);
        bytes.extend_from_slice(&idat);
        bytes.extend_from_slice(&idat_crc.to_be_bytes());
        // IEND chunk
        bytes.extend_from_slice(&0_u32.to_be_bytes());
        bytes.extend_from_slice(b"IEND");
        bytes.extend_from_slice(&0xAE42_6082_u32.to_be_bytes());
        fs::write(path, bytes).expect("write synthetic png header");
    }

    fn crc32_ieee(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                if crc & 1 == 1 {
                    crc = (crc >> 1) ^ 0xEDB8_8320;
                } else {
                    crc >>= 1;
                }
            }
        }
        !crc
    }
}

#[cfg(test)]
mod tests {
    use image::{ImageBuffer, Rgb};
    use tempfile::tempdir;

    use crate::transport::CoreErrorCode;

    use super::{
        ImageGuardScope, ImageTransferDirection, MAX_THUMBNAIL_BYTES, generate_safe_thumbnail,
        test_helpers::write_synthetic_png_header, validate_image_dimensions,
    };

    #[test]
    fn image_bomb_8193x100_is_rejected_before_decode_on_both_upload_and_download() {
        // Arrange: 45-byte synthetic PNG claiming 8193 x 100 px
        let dir = tempdir().expect("tempdir");
        let bomb_path = dir.path().join("bomb_8193x100.png");
        write_synthetic_png_header(&bomb_path, 8_193, 100);

        // Act
        let upload_err = validate_image_dimensions(
            &bomb_path,
            ImageGuardScope::MainImage,
            ImageTransferDirection::Upload,
        )
        .expect_err("upload bomb must be rejected");
        let download_err = validate_image_dimensions(
            &bomb_path,
            ImageGuardScope::MainImage,
            ImageTransferDirection::Download,
        )
        .expect_err("download bomb must be rejected");

        // Assert
        assert_eq!(upload_err.code(), CoreErrorCode::InvalidInput);
        assert_eq!(
            upload_err.user_hint_key(),
            "error.media.image_dimensions_exceeded"
        );
        assert_eq!(download_err.code(), CoreErrorCode::InvalidInput);
        assert_eq!(
            download_err.user_hint_key(),
            "error.media.image_dimensions_exceeded"
        );
    }

    #[test]
    fn thumbnail_bomb_1025x100_is_rejected_on_both_upload_and_download() {
        // Arrange
        let dir = tempdir().expect("tempdir");
        let thumb_bomb = dir.path().join("thumb_1025x100.png");
        write_synthetic_png_header(&thumb_bomb, 1_025, 100);

        // Act
        let upload_err = validate_image_dimensions(
            &thumb_bomb,
            ImageGuardScope::Thumbnail,
            ImageTransferDirection::Upload,
        )
        .expect_err("thumbnail upload > 1024px must be rejected");
        let download_err = validate_image_dimensions(
            &thumb_bomb,
            ImageGuardScope::Thumbnail,
            ImageTransferDirection::Download,
        )
        .expect_err("thumbnail download > 1024px must be rejected");

        // Assert
        assert_eq!(upload_err.code(), CoreErrorCode::InvalidInput);
        assert_eq!(
            upload_err.user_hint_key(),
            "error.media.image_dimensions_exceeded"
        );
        assert_eq!(download_err.code(), CoreErrorCode::InvalidInput);
        assert_eq!(
            download_err.user_hint_key(),
            "error.media.image_dimensions_exceeded"
        );
    }

    #[test]
    fn valid_image_passes_guard_and_generates_bounded_thumbnail() {
        // Arrange
        let dir = tempdir().expect("tempdir");
        let src_path = dir.path().join("photo.png");
        let thumb_path = dir.path().join("thumbs").join("photo_thumb.jpg");
        let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(1_600, 900, |x, y| {
            Rgb([(x % 255) as u8, (y % 255) as u8, 96])
        });
        img.save(&src_path).expect("save sample png");

        // Act
        let dims = validate_image_dimensions(
            &src_path,
            ImageGuardScope::MainImage,
            ImageTransferDirection::Upload,
        )
        .expect("valid image must pass");
        let generated =
            generate_safe_thumbnail(&src_path, &thumb_path, 512).expect("generate thumbnail");

        // Assert
        assert_eq!(dims.width, 1_600);
        assert_eq!(dims.height, 900);
        assert!(generated.width <= 512);
        assert!(generated.height <= 512);
        assert!(generated.size_bytes > 0 && generated.size_bytes <= MAX_THUMBNAIL_BYTES);
        assert!(thumb_path.exists());
    }
}

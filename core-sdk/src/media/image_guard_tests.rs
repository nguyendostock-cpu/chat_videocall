//! Unit tests and synthetic PNG header fixture for the 2-way Image Bomb Guard.

use std::fs;
use std::path::Path;

use image::{ImageBuffer, Rgb};
use tempfile::tempdir;

use crate::transport::CoreErrorCode;

use super::{
    ImageGuardScope, ImageTransferDirection, MAX_THUMBNAIL_BYTES, generate_safe_thumbnail,
    validate_image_dimensions,
};

/// Writes a minimal valid PNG signature + `IHDR` chunk claiming arbitrary `(width, height)`
/// in ~57 bytes so tests can verify header-only bomb rejection without allocating gigabytes.
pub(crate) fn write_synthetic_png_header(path: &Path, width: u32, height: u32) {
    let mut bytes = Vec::with_capacity(57);
    bytes.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    bytes.extend_from_slice(&13_u32.to_be_bytes());

    let mut ihdr = Vec::with_capacity(17);
    ihdr.extend_from_slice(b"IHDR");
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    bytes.extend_from_slice(&ihdr);
    bytes.extend_from_slice(&crc32_ieee(&ihdr).to_be_bytes());

    let idat_payload = [
        0x78_u8, 0x01, 0x01, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x01,
    ];
    bytes.extend_from_slice(&11_u32.to_be_bytes());
    let mut idat = Vec::with_capacity(4 + idat_payload.len());
    idat.extend_from_slice(b"IDAT");
    idat.extend_from_slice(&idat_payload);
    bytes.extend_from_slice(&idat);
    bytes.extend_from_slice(&crc32_ieee(&idat).to_be_bytes());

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

#[test]
fn image_bomb_8193x100_is_rejected_before_decode_on_both_upload_and_download() {
    // Arrange: synthetic PNG claiming 8193 x 100 px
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

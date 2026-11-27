//! Unit tests and synthetic header fixtures for the 2-way Image Bomb Guard, `Avatar` scope, and
//! pure-Rust 10-byte `GIF87a`/`GIF89a` header parser (`HRK-G2-01`, Wave 5.2 `M2`).

use std::fs;
use std::path::Path;

use image::{ImageBuffer, Rgb};
use tempfile::tempdir;

use crate::transport::CoreErrorCode;

use super::{
    ImageGuardScope, ImageTransferDirection, MAX_AVATAR_FILE_BYTES, MAX_THUMBNAIL_BYTES,
    generate_safe_thumbnail, is_gif_file, parse_gif_header_dimensions, validate_image_dimensions,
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

/// Writes a minimal 14-byte `GIF89a` (or `GIF87a`) file with arbitrary `(width, height)`.
pub(crate) fn write_synthetic_gif(path: &Path, version89: bool, width: u16, height: u16) {
    let mut bytes = Vec::with_capacity(14);
    bytes.extend_from_slice(if version89 { b"GIF89a" } else { b"GIF87a" });
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x3B]);
    fs::write(path, bytes).expect("write synthetic gif");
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
    let dir = tempdir().expect("tempdir");
    let bomb_path = dir.path().join("bomb_8193x100.png");
    write_synthetic_png_header(&bomb_path, 8_193, 100);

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
    let dir = tempdir().expect("tempdir");
    let thumb_bomb = dir.path().join("thumb_1025x100.png");
    write_synthetic_png_header(&thumb_bomb, 1_025, 100);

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
    let dir = tempdir().expect("tempdir");
    let src_path = dir.path().join("photo.png");
    let thumb_path = dir.path().join("thumbs").join("photo_thumb.jpg");
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(1_600, 900, |x, y| {
        Rgb([(x % 255) as u8, (y % 255) as u8, 96])
    });
    img.save(&src_path).expect("save sample png");

    let dims = validate_image_dimensions(
        &src_path,
        ImageGuardScope::MainImage,
        ImageTransferDirection::Upload,
    )
    .expect("valid image must pass");
    let generated =
        generate_safe_thumbnail(&src_path, &thumb_path, 512).expect("generate thumbnail");

    assert_eq!(dims.width, 1_600);
    assert_eq!(dims.height, 900);
    assert!(generated.width <= 512);
    assert!(generated.height <= 512);
    assert!(generated.size_bytes > 0 && generated.size_bytes <= MAX_THUMBNAIL_BYTES);
    assert!(thumb_path.exists());
}

#[test]
fn avatar_scope_enforces_5_mib_ceiling_and_8192_dimension_cap() {
    let dir = tempdir().expect("tempdir");
    let oversized_avatar = dir.path().join("huge_avatar.png");
    write_synthetic_png_header(&oversized_avatar, 512, 512);
    let mut bytes = fs::read(&oversized_avatar).expect("read png");
    bytes.resize(usize::try_from(MAX_AVATAR_FILE_BYTES).expect("fits") + 1, 0);
    fs::write(&oversized_avatar, bytes).expect("write oversized avatar");

    let bomb_avatar = dir.path().join("bomb_avatar.png");
    write_synthetic_png_header(&bomb_avatar, 8_193, 512);

    let size_err = validate_image_dimensions(
        &oversized_avatar,
        ImageGuardScope::Avatar,
        ImageTransferDirection::Upload,
    )
    .expect_err("avatar > 5 MiB must fail");
    let dim_err = validate_image_dimensions(
        &bomb_avatar,
        ImageGuardScope::Avatar,
        ImageTransferDirection::Upload,
    )
    .expect_err("avatar > 8192px must fail");

    assert_eq!(size_err.code(), CoreErrorCode::PayloadTooLarge);
    assert_eq!(dim_err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(
        dim_err.user_hint_key(),
        "error.media.image_dimensions_exceeded"
    );
}

#[test]
fn gif_10byte_parser_allows_valid_main_image_rejects_bomb_and_rejects_avatar() {
    let dir = tempdir().expect("tempdir");
    let ok_gif89 = dir.path().join("dance.gif");
    let ok_gif87 = dir.path().join("retro.gif");
    let bomb_gif = dir.path().join("bomb.gif");
    write_synthetic_gif(&ok_gif89, true, 640, 480);
    write_synthetic_gif(&ok_gif87, false, 320, 240);
    write_synthetic_gif(&bomb_gif, true, 9_000, 9_000);

    assert_eq!(
        parse_gif_header_dimensions(b"GIF89a\x80\x02\xE0\x01"),
        Some((640, 480))
    );
    assert_eq!(parse_gif_header_dimensions(b"PNG89a\x01\x00\x01\x00"), None);
    assert!(is_gif_file(&ok_gif89));

    let dims89 = validate_image_dimensions(
        &ok_gif89,
        ImageGuardScope::MainImage,
        ImageTransferDirection::Upload,
    )
    .expect("valid GIF89a passes MainImage");
    let dims87 = validate_image_dimensions(
        &ok_gif87,
        ImageGuardScope::MainImage,
        ImageTransferDirection::Download,
    )
    .expect("valid GIF87a passes MainImage");
    let bomb_err = validate_image_dimensions(
        &bomb_gif,
        ImageGuardScope::MainImage,
        ImageTransferDirection::Upload,
    )
    .expect_err("9000x9000 GIF bomb must fail");
    let avatar_err = validate_image_dimensions(
        &ok_gif89,
        ImageGuardScope::Avatar,
        ImageTransferDirection::Upload,
    )
    .expect_err("GIF in Avatar scope must be rejected");
    let thumb_err = validate_image_dimensions(
        &ok_gif89,
        ImageGuardScope::Thumbnail,
        ImageTransferDirection::Download,
    )
    .expect_err("GIF in Thumbnail scope must be rejected");

    assert_eq!((dims89.width, dims89.height), (640, 480));
    assert_eq!((dims87.width, dims87.height), (320, 240));
    assert_eq!(
        bomb_err.user_hint_key(),
        "error.media.image_dimensions_exceeded"
    );
    assert_eq!(avatar_err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(thumb_err.code(), CoreErrorCode::InvalidInput);
}

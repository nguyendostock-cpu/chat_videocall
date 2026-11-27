//! Unit tests for EXIF/GPS/XMP/IPTC/COM sanitization, Orientation baking (Standard),
//! container-level HD stripping preserving only `0x0112`, PNG/WebP stripping, and Image Bomb
//! pre-decode enforcement (`ATT-09`, `HRK-W51-04`, Wave 5.2 `M2`).

use std::fs;
use std::io::Cursor;

use image::{ImageBuffer, Rgb, Rgba};
use tempfile::tempdir;

use crate::media::image_guard::ImageGuardScope;
use crate::media::image_guard::tests::{write_synthetic_gif, write_synthetic_png_header};
use crate::transport::CoreErrorCode;

use super::{
    MAX_STANDARD_IMAGE_EDGE, parse_tiff_orientation, read_file_exif_orientation,
    sanitize_image_file, strip_container_metadata_bytes,
};

fn build_exif_app1(orientation: u16, gps_marker_text: &[u8]) -> Vec<u8> {
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"MM");
    tiff.extend_from_slice(&42_u16.to_be_bytes());
    tiff.extend_from_slice(&8_u32.to_be_bytes());
    tiff.extend_from_slice(&2_u16.to_be_bytes());
    tiff.extend_from_slice(&0x010F_u16.to_be_bytes());
    tiff.extend_from_slice(&2_u16.to_be_bytes());
    tiff.extend_from_slice(
        &u32::try_from(gps_marker_text.len())
            .expect("len")
            .to_be_bytes(),
    );
    tiff.extend_from_slice(&38_u32.to_be_bytes());
    tiff.extend_from_slice(&0x0112_u16.to_be_bytes());
    tiff.extend_from_slice(&3_u16.to_be_bytes());
    tiff.extend_from_slice(&1_u32.to_be_bytes());
    tiff.extend_from_slice(&orientation.to_be_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0_u32.to_be_bytes());
    tiff.extend_from_slice(gps_marker_text);

    let mut seg = Vec::new();
    let app1_len = u16::try_from(2 + 6 + tiff.len()).expect("len");
    seg.extend_from_slice(&[0xFF, 0xE1]);
    seg.extend_from_slice(&app1_len.to_be_bytes());
    seg.extend_from_slice(b"Exif\0\0");
    seg.extend_from_slice(&tiff);
    seg
}

fn push_jpeg_seg(out: &mut Vec<u8>, marker: u8, payload: &[u8]) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&u16::try_from(2 + payload.len()).expect("len").to_be_bytes());
    out.extend_from_slice(payload);
}

fn build_jpeg_with_exif_gps_xmp_com(
    width: u32,
    height: u32,
    orientation: u16,
    gps_marker_text: &[u8],
) -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(width, height, |x, y| {
        if x < width / 2 && y < height / 2 {
            Rgb([255, 0, 0])
        } else {
            Rgb([20, 120, 220])
        }
    });
    let mut base_jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut base_jpeg, 90)
        .encode_image(&img)
        .expect("encode base jpeg");
    assert!(base_jpeg.starts_with(&[0xFF, 0xD8]));

    let mut out = Vec::new();
    out.extend_from_slice(&[0xFF, 0xD8]);
    out.extend_from_slice(&build_exif_app1(orientation, gps_marker_text));
    push_jpeg_seg(
        &mut out,
        0xE1,
        b"http://ns.adobe.com/xap/1.0/\0<xmp>SECRET-GPS-LAT-10.77</xmp>",
    );
    push_jpeg_seg(&mut out, 0xED, b"Photoshop 3.0\0SECRET-IPTC-AUTHOR");
    push_jpeg_seg(&mut out, 0xFE, b"SECRET-COMMENT-CAMERA-SERIAL");
    out.extend_from_slice(&base_jpeg[2..]);
    out
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn standard_mode_bakes_orientation_downscales_2048_and_strips_all_exif_gps() {
    let dir = tempdir().expect("tempdir");
    let src = dir.path().join("portrait_raw.jpg");
    let dst = dir.path().join("portrait_clean.jpg");
    let raw = build_jpeg_with_exif_gps_xmp_com(2_400, 1_200, 6, b"GPS_SENSITIVE_COORDS_21.0285\0");
    fs::write(&src, &raw).expect("write raw");

    let out = sanitize_image_file(&src, &dst, ImageGuardScope::MainImage, false)
        .expect("standard sanitize");
    let clean_bytes = fs::read(&dst).expect("read clean");

    assert_eq!(out.mime_type, "image/jpeg");
    assert_eq!(out.extension, "jpg");
    assert!(out.width <= MAX_STANDARD_IMAGE_EDGE && out.height <= MAX_STANDARD_IMAGE_EDGE);
    assert!(
        out.height > out.width,
        "Orientation 6 must bake portrait {}x{}",
        out.width,
        out.height
    );
    assert_eq!(read_file_exif_orientation(&dst), None);
    assert!(!contains_subslice(&clean_bytes, b"GPS_SENSITIVE"));
    assert!(!contains_subslice(&clean_bytes, b"SECRET-GPS-LAT"));
    assert!(!contains_subslice(&clean_bytes, b"SECRET-IPTC"));
    assert!(!contains_subslice(&clean_bytes, b"SECRET-COMMENT"));
    assert!(!contains_subslice(&clean_bytes, b"Exif\0\0"));
}

#[test]
fn standard_mode_preserves_alpha_as_clean_png() {
    let dir = tempdir().expect("tempdir");
    let src = dir.path().join("sticker.png");
    let dst = dir.path().join("sticker_clean.png");
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(200, 120, |x, _| {
        if x < 100 {
            Rgba([255, 10, 10, 128])
        } else {
            Rgba([0, 0, 0, 0])
        }
    });
    img.save(&src).expect("save rgba png");

    let out = sanitize_image_file(&src, &dst, ImageGuardScope::MainImage, false)
        .expect("sanitize alpha png");
    let decoded = image::open(&dst).expect("reopen clean png");

    assert_eq!(out.mime_type, "image/png");
    assert_eq!(out.extension, "png");
    assert!(decoded.color().has_alpha());
    assert_eq!((out.width, out.height), (200, 120));
}

#[test]
fn hd_mode_strips_gps_xmp_iptc_com_without_reencode_and_preserves_only_orientation_0112() {
    let dir = tempdir().expect("tempdir");
    let src = dir.path().join("hd_portrait.jpg");
    let dst = dir.path().join("hd_clean.jpg");
    let raw = build_jpeg_with_exif_gps_xmp_com(300, 180, 6, b"CAMERA_SERIAL_XYZ_GPS\0");
    fs::write(&src, &raw).expect("write hd");

    let out =
        sanitize_image_file(&src, &dst, ImageGuardScope::MainImage, true).expect("hd sanitize");
    let cleaned = fs::read(&dst).expect("read hd clean");

    assert_eq!(out.mime_type, "image/jpeg");
    assert_eq!(out.orientation_preserved, Some(6));
    assert_eq!(read_file_exif_orientation(&dst), Some(6));
    assert!(!contains_subslice(&cleaned, b"CAMERA_SERIAL_XYZ_GPS"));
    assert!(!contains_subslice(&cleaned, b"SECRET-GPS-LAT"));
    assert!(!contains_subslice(&cleaned, b"SECRET-IPTC"));
    assert!(!contains_subslice(&cleaned, b"SECRET-COMMENT"));
    let dec_orig = image::load_from_memory(&raw)
        .expect("orig decode")
        .to_rgb8();
    let dec_clean = image::load_from_memory(&cleaned)
        .expect("clean decode")
        .to_rgb8();
    assert_eq!(dec_orig.as_raw(), dec_clean.as_raw());
}

#[test]
fn hd_mode_with_orientation_1_emits_zero_exif_segments() {
    let raw = build_jpeg_with_exif_gps_xmp_com(120, 80, 1, b"GPS_SHOULD_VANISH\0");
    let stripped = strip_container_metadata_bytes(&raw).expect("strip orient=1");

    assert_eq!(
        (stripped.mime_type, stripped.extension, stripped.orientation),
        ("image/jpeg", "jpg", None)
    );
    assert!(!contains_subslice(&stripped.bytes, b"Exif\0\0"));
    assert!(!contains_subslice(&stripped.bytes, b"GPS_SHOULD_VANISH"));
}

#[test]
fn hd_mode_strips_png_text_and_exif_while_preserving_orientation_in_minimal_exif_chunk() {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(40, 20, |_, _| Rgb([10, 20, 30]));
    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .expect("write png");

    let iend_pos = png_bytes.len() - 12;
    let mut dirty = png_bytes[..iend_pos].to_vec();
    let text_chunk_body = b"tEXtAuthor\0PRIVATE_GPS_TAG";
    dirty.extend_from_slice(
        &u32::try_from(text_chunk_body.len() - 4)
            .expect("l")
            .to_be_bytes(),
    );
    dirty.extend_from_slice(text_chunk_body);
    dirty.extend_from_slice(&0_u32.to_be_bytes());

    let mut tiff = vec![
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0,
    ];
    tiff.extend_from_slice(b"SECRET_PNG_EXIF_GPS");
    dirty.extend_from_slice(&u32::try_from(tiff.len()).expect("l").to_be_bytes());
    dirty.extend_from_slice(b"eXIf");
    dirty.extend_from_slice(&tiff);
    dirty.extend_from_slice(&0_u32.to_be_bytes());
    dirty.extend_from_slice(&png_bytes[iend_pos..]);

    let stripped = strip_container_metadata_bytes(&dirty).expect("strip png");

    assert_eq!(
        (stripped.mime_type, stripped.extension, stripped.orientation),
        ("image/png", "png", Some(8))
    );
    assert!(!contains_subslice(&stripped.bytes, b"PRIVATE_GPS_TAG"));
    assert!(!contains_subslice(&stripped.bytes, b"SECRET_PNG_EXIF_GPS"));
    assert!(contains_subslice(&stripped.bytes, b"eXIf"));
    let dec = image::load_from_memory(&stripped.bytes).expect("cleaned png decodes");
    assert_eq!((dec.width(), dec.height()), (40, 20));
}

#[test]
fn hd_mode_strips_webp_exif_and_xmp_and_preserves_orientation_when_needed() {
    let vp8x_data = [0x0C_u8, 0, 0, 0, 9, 0, 0, 9, 0, 0];
    let vp8_dummy = [0x11_u8, 0x22, 0x33, 0x44];
    let mut exif_payload = vec![
        b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 3, 0, 0, 0, 0, 0, 0,
    ];
    exif_payload.extend_from_slice(b"WEBP_SECRET_GPS");
    let xmp_payload = b"<x:xmpmeta>WEBP_SECRET_XMP</x:xmpmeta>";

    let mut webp = Vec::new();
    webp.extend_from_slice(b"RIFF\0\0\0\0WEBP");
    for (fourcc, data) in [
        (b"VP8X", vp8x_data.as_slice()),
        (b"VP8 ", vp8_dummy.as_slice()),
        (b"EXIF", exif_payload.as_slice()),
        (b"XMP ", xmp_payload.as_slice()),
    ] {
        webp.extend_from_slice(fourcc);
        webp.extend_from_slice(&u32::try_from(data.len()).expect("len").to_le_bytes());
        webp.extend_from_slice(data);
        if data.len() & 1 == 1 {
            webp.push(0);
        }
    }
    let riff_sz = u32::try_from(webp.len() - 8).expect("riff");
    webp[4..8].copy_from_slice(&riff_sz.to_le_bytes());

    let stripped = strip_container_metadata_bytes(&webp).expect("strip webp");

    assert_eq!(
        (stripped.mime_type, stripped.extension, stripped.orientation),
        ("image/webp", "webp", Some(3))
    );
    assert!(!contains_subslice(&stripped.bytes, b"WEBP_SECRET_GPS"));
    assert!(!contains_subslice(&stripped.bytes, b"WEBP_SECRET_XMP"));
    assert!(!contains_subslice(&stripped.bytes, b"XMP "));
    assert!(contains_subslice(&stripped.bytes, b"EXIF"));
    let vp8x_pos = stripped
        .bytes
        .windows(4)
        .position(|w| w == b"VP8X")
        .expect("vp8x");
    assert_eq!(stripped.bytes[vp8x_pos + 8] & 0x04, 0);
    assert_eq!(stripped.bytes[vp8x_pos + 8] & 0x08, 0x08);
}

#[test]
fn sanitize_enforces_image_bomb_guard_before_decode_and_handles_gif() {
    let dir = tempdir().expect("tempdir");
    let bomb = dir.path().join("bomb.png");
    let dst = dir.path().join("out.jpg");
    write_synthetic_png_header(&bomb, 9_000, 9_000);

    let err = sanitize_image_file(&bomb, &dst, ImageGuardScope::MainImage, false)
        .expect_err("image bomb must be rejected before decode");
    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(err.user_hint_key(), "error.media.image_dimensions_exceeded");
    assert!(!dst.exists());

    let gif_src = dir.path().join("anim.gif");
    let gif_dst = dir.path().join("staged.gif");
    write_synthetic_gif(&gif_src, true, 320, 240);
    let gif_out = sanitize_image_file(&gif_src, &gif_dst, ImageGuardScope::MainImage, false)
        .expect("gif staged untouched");
    assert!(gif_out.is_gif);
    assert_eq!((gif_out.width, gif_out.height), (320, 240));
    assert_eq!(
        parse_tiff_orientation(&[
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0,
            0
        ]),
        Some(6)
    );
}

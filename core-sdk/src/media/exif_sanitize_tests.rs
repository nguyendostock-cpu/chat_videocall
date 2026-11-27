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

#[test]
fn progressive_multiscan_jpeg_strips_mid_scan_metadata_jfxx_and_post_eoi_fail_closed() {
    let mut raw = vec![0xFF, 0xD8];
    let mut jfif_with_thumb = b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x01\x01".to_vec();
    jfif_with_thumb.extend_from_slice(b"RGB");
    push_jpeg_seg(&mut raw, 0xE0, &jfif_with_thumb);
    push_jpeg_seg(&mut raw, 0xE0, b"JFXX\0\x10SECRET_JFXX_THUMB");
    raw.extend_from_slice(&build_exif_app1(6, b"PROG_GPS_SECRET\0"));
    push_jpeg_seg(&mut raw, 0xC2, &[8, 0, 16, 0, 16, 1, 1, 0x11, 0]);
    push_jpeg_seg(&mut raw, 0xDA, &[1, 1, 0, 0, 0, 0]);
    raw.extend_from_slice(&[0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56]);
    push_jpeg_seg(&mut raw, 0xFE, b"MID_SCAN_COM_SECRET");
    push_jpeg_seg(&mut raw, 0xE2, b"ICC_PROFILE\0MID_SCAN_ICC");
    push_jpeg_seg(&mut raw, 0xDA, &[1, 1, 0, 1, 63, 0]);
    raw.extend_from_slice(&[0x78, 0x9A, 0xFF, 0xD9]);
    raw.extend_from_slice(b"ULTRAHDR_MPF_TRAILER_SECRET\xFF\xD8\xFF\xD9");

    let stripped = strip_container_metadata_bytes(&raw).expect("strip progressive jpeg");
    assert_eq!(stripped.orientation, Some(6));
    assert!(stripped.bytes.ends_with(&[0xFF, 0xD9]));
    assert!(!contains_subslice(&stripped.bytes, b"SECRET_JFXX_THUMB"));
    assert!(!contains_subslice(&stripped.bytes, b"PROG_GPS_SECRET"));
    assert!(!contains_subslice(&stripped.bytes, b"MID_SCAN_COM_SECRET"));
    assert!(!contains_subslice(&stripped.bytes, b"MID_SCAN_ICC"));
    assert!(!contains_subslice(&stripped.bytes, b"ULTRAHDR_MPF_TRAILER"));
    assert!(contains_subslice(
        &stripped.bytes,
        &[0xFF, 0x00, 0x34, 0xFF, 0xD0]
    ));
    assert!(contains_subslice(
        &stripped.bytes,
        &[0x78, 0x9A, 0xFF, 0xD9]
    ));
    assert!(contains_subslice(&stripped.bytes, b"JFIF\0"));

    let missing_eoi = &raw[..raw.len() - b"ULTRAHDR_MPF_TRAILER_SECRET\xFF\xD8\xFF\xD9".len() - 2];
    let err =
        strip_container_metadata_bytes(missing_eoi).expect_err("missing EOI must fail closed");
    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
}

#[test]
fn png_allowlist_strips_iccp_cabx_and_trailing_bytes_and_fails_closed() {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
        ImageBuffer::from_fn(24, 24, |_, _| Rgb([40, 80, 120]));
    let mut png = Vec::new();
    img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode png");
    let iend_pos = png.len() - 12;
    let mut dirty = png[..iend_pos].to_vec();
    for (ct, payload) in [
        (*b"iCCP", b"SECRET_ICC_PROFILE_NAME\0\0payload".as_slice()),
        (*b"caBX", b"SECRET_C2PA_JUMBF_PROVENANCE".as_slice()),
        (*b"iTXt", b"Comment\0\0\0\0\0SECRET_ITXT".as_slice()),
    ] {
        dirty.extend_from_slice(&u32::try_from(payload.len()).expect("len").to_be_bytes());
        dirty.extend_from_slice(&ct);
        dirty.extend_from_slice(payload);
        dirty.extend_from_slice(&0_u32.to_be_bytes());
    }
    dirty.extend_from_slice(&png[iend_pos..]);
    dirty.extend_from_slice(b"TRAILING_PNG_SECRET_BYTES");

    let stripped = strip_container_metadata_bytes(&dirty).expect("strip png");
    assert!(!contains_subslice(&stripped.bytes, b"iCCP"));
    assert!(!contains_subslice(&stripped.bytes, b"caBX"));
    assert!(!contains_subslice(&stripped.bytes, b"iTXt"));
    assert!(!contains_subslice(&stripped.bytes, b"SECRET_ICC_PROFILE"));
    assert!(!contains_subslice(&stripped.bytes, b"SECRET_C2PA"));
    assert!(!contains_subslice(&stripped.bytes, b"TRAILING_PNG_SECRET"));
    let dec = image::load_from_memory(&stripped.bytes).expect("cleaned png decodes");
    assert_eq!((dec.width(), dec.height()), (24, 24));

    let missing_iend = &png[..iend_pos];
    assert_eq!(
        strip_container_metadata_bytes(missing_iend)
            .expect_err("missing IEND must fail closed")
            .code(),
        CoreErrorCode::InvalidInput
    );
}

#[test]
fn webp_allowlist_strips_iccp_and_clears_vp8x_0x2c_flags() {
    let vp8x = [0x3C_u8, 0, 0, 0, 9, 0, 0, 9, 0, 0];
    let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
    for (cc, data) in [
        (b"VP8X", vp8x.as_slice()),
        (b"ICCP", b"SECRET_WEBP_ICC_PROFILE".as_slice()),
        (b"ALPH", &[0x00_u8, 0x11, 0x22, 0x33]),
        (b"VP8 ", &[0xAA_u8, 0xBB, 0xCC, 0xDD]),
        (b"XMP ", b"SECRET_WEBP_XMP".as_slice()),
        (b"JUNK", b"SECRET_UNKNOWN_CHUNK".as_slice()),
    ] {
        webp.extend_from_slice(cc);
        webp.extend_from_slice(&u32::try_from(data.len()).expect("len").to_le_bytes());
        webp.extend_from_slice(data);
        if data.len() & 1 == 1 {
            webp.push(0);
        }
    }
    let riff_sz = u32::try_from(webp.len() - 8).expect("riff");
    webp[4..8].copy_from_slice(&riff_sz.to_le_bytes());
    webp.extend_from_slice(b"WEBP_TRAILING_SECRET");

    let stripped = strip_container_metadata_bytes(&webp).expect("strip webp");
    assert!(!contains_subslice(&stripped.bytes, b"ICCP"));
    assert!(!contains_subslice(&stripped.bytes, b"SECRET_WEBP_ICC"));
    assert!(!contains_subslice(&stripped.bytes, b"SECRET_WEBP_XMP"));
    assert!(!contains_subslice(&stripped.bytes, b"JUNK"));
    assert!(!contains_subslice(&stripped.bytes, b"WEBP_TRAILING_SECRET"));
    assert!(contains_subslice(&stripped.bytes, b"ALPH"));
    assert!(contains_subslice(&stripped.bytes, b"VP8 "));
    let vp8x_pos = stripped
        .bytes
        .windows(4)
        .position(|w| w == b"VP8X")
        .expect("vp8x");
    assert_eq!(stripped.bytes[vp8x_pos + 8] & 0x2C, 0);
    assert_eq!(stripped.bytes[vp8x_pos + 8] & 0x10, 0x10);
}

#[test]
fn gif_standard_and_hd_scrub_comment_xmp_plaintext_trailing_and_fail_closed() {
    let dir = tempdir().expect("tempdir");
    let src = dir.path().join("dirty.gif");
    let mut gif = Vec::new();
    gif.extend_from_slice(b"GIF89a");
    gif.extend_from_slice(&16_u16.to_le_bytes());
    gif.extend_from_slice(&16_u16.to_le_bytes());
    gif.extend_from_slice(&[0x00, 0x00, 0x00]);
    gif.extend_from_slice(&[0x21, 0xFF, 11]);
    gif.extend_from_slice(b"NETSCAPE2.0");
    gif.extend_from_slice(&[3, 1, 0, 0, 0]);
    gif.extend_from_slice(&[0x21, 0xF9, 4, 0, 10, 0, 0, 0]);
    gif.extend_from_slice(&[0x21, 0xFE, 18]);
    gif.extend_from_slice(b"SECRET_GIF_COMMENT");
    gif.push(0);
    gif.extend_from_slice(&[0x21, 0xFF, 11]);
    gif.extend_from_slice(b"XMP DataXMP");
    gif.extend_from_slice(b"<xmp>SECRET_GIF_XMP_GPS</xmp>");
    gif.push(0x01);
    for b in (0_u8..=0xFF).rev() {
        gif.push(b);
    }
    gif.push(0x00);
    gif.extend_from_slice(&[0x21, 0x01, 12, 0, 0, 0, 0, 8, 0, 8, 0, 8, 8, 1, 0, 11]);
    gif.extend_from_slice(b"SECRET_PTXT");
    gif.push(0);
    gif.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x4C, 0x01, 0]);
    gif.push(0x3B);
    gif.extend_from_slice(b"GIF_TRAILING_SECRET");
    fs::write(&src, &gif).expect("write dirty gif");

    for preserve_hd in [false, true] {
        let dst = dir.path().join(format!("clean_hd_{preserve_hd}.gif"));
        let out = sanitize_image_file(&src, &dst, ImageGuardScope::MainImage, preserve_hd)
            .expect("sanitize gif");
        let clean = fs::read(&dst).expect("read clean gif");
        assert!(out.is_gif);
        assert!(clean.ends_with(&[0x3B]));
        assert!(contains_subslice(&clean, b"NETSCAPE2.0"));
        assert!(contains_subslice(&clean, &[0x21, 0xF9, 4, 0, 10, 0, 0, 0]));
        assert!(contains_subslice(
            &clean,
            &[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]
        ));
        assert!(!contains_subslice(&clean, b"SECRET_GIF_COMMENT"));
        assert!(!contains_subslice(&clean, b"XMP DataXMP"));
        assert!(!contains_subslice(&clean, b"SECRET_GIF_XMP_GPS"));
        assert!(!contains_subslice(&clean, b"SECRET_PTXT"));
        assert!(!contains_subslice(&clean, b"GIF_TRAILING_SECRET"));
    }

    let missing_trailer = &gif[..gif.len() - b"GIF_TRAILING_SECRET".len() - 1];
    assert_eq!(
        strip_container_metadata_bytes(missing_trailer)
            .expect_err("GIF missing 0x3B must fail closed")
            .code(),
        CoreErrorCode::InvalidInput
    );
}

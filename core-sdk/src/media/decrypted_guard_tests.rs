//! Unit tests for hardened post-decryption security guard (`SEC-W53-H02`):
//! 8 KiB padded SVG/XML/comment/UTF-16 rejection, unconditional raster bomb & 32 MP pixel cap,
//! and dangerous file extension blocking.

use std::fs;

use tempfile::tempdir;

use crate::media::image_guard::tests::write_synthetic_png_header;
use crate::transport::CoreErrorCode;

use super::{
    contains_dangerous_magic_or_markup, has_dangerous_file_extension,
    validate_decrypted_file_async, validate_decrypted_file_with_name_async,
};

#[test]
fn rejects_8kib_padded_svg_xml_comments_and_utf16_markup() {
    let mut padded_svg = vec![b' '; 7_900];
    padded_svg.extend_from_slice(b"<SVG onload=alert(1)></SVG>");
    assert!(contains_dangerous_magic_or_markup(&padded_svg));

    let mut padded_comment_script = b"<!-- ".to_vec();
    padded_comment_script.resize(6_000, b'a');
    padded_comment_script.extend_from_slice(b" -->\n<script>alert(1)</script>");
    assert!(contains_dangerous_magic_or_markup(&padded_comment_script));

    let xml_prolog = b"\xef\xbb\xbf<?xml version=\"1.0\"?><math></math>";
    assert!(contains_dangerous_magic_or_markup(xml_prolog));

    let mut le_utf16 = vec![0xFF, 0xFE];
    for ch in "<svg></svg>".bytes() {
        le_utf16.push(ch);
        le_utf16.push(0x00);
    }
    assert!(contains_dangerous_magic_or_markup(&le_utf16));

    let mut be_utf16 = vec![0xFE, 0xFF];
    for ch in "<!DOCTYPE html>".bytes() {
        be_utf16.push(0x00);
        be_utf16.push(ch);
    }
    assert!(contains_dangerous_magic_or_markup(&be_utf16));

    for payload in [
        b"javascript:alert(1)".as_slice(),
        b"<iframe src='x'></iframe>".as_slice(),
        b"<object data='x'></object>".as_slice(),
        b"<embed src='x'>".as_slice(),
        b"<head><meta http-equiv='refresh'></head>".as_slice(),
        b"<body><img src=x onerror=alert(1)></body>".as_slice(),
    ] {
        assert!(
            contains_dangerous_magic_or_markup(payload),
            "must block active payload"
        );
    }

    assert!(!contains_dangerous_magic_or_markup(
        b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n"
    ));
}

#[tokio::test]
async fn unconditionally_guards_raster_image_bomb_disguised_as_file_and_32mp_cap() {
    let dir = tempdir().expect("tempdir");

    let disguised_bomb = dir.path().join("fake.pdf");
    write_synthetic_png_header(&disguised_bomb, 8_193, 100);
    let err = validate_decrypted_file_async(disguised_bomb, "FILE".to_owned(), false)
        .await
        .expect_err("disguised PNG bomb must be rejected even when media_kind=FILE");
    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(err.user_hint_key(), "error.media.image_dimensions_exceeded");

    let over_32mp = dir.path().join("over32mp.bin");
    write_synthetic_png_header(&over_32mp, 6_000, 6_000);
    let cap_err = validate_decrypted_file_async(over_32mp, "FILE".to_owned(), false)
        .await
        .expect_err("36 MP image exceeds 33_554_432 px cap");
    assert_eq!(cap_err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(
        cap_err.user_hint_key(),
        "error.media.image_dimensions_exceeded"
    );

    let ok_png = dir.path().join("small_as_file.bin");
    write_synthetic_png_header(&ok_png, 320, 240);
    let dims = validate_decrypted_file_async(ok_png, "FILE".to_owned(), false)
        .await
        .expect("valid png passes")
        .expect("dims extracted");
    assert_eq!((dims.width, dims.height), (320, 240));
}

#[tokio::test]
async fn rejects_dangerous_extensions_case_insensitive_with_trailing_dots_and_spaces() {
    for bad in [
        "malware.EXE",
        "dropper.dll",
        "install.msi",
        "run.bat... ",
        "script.cmd ",
        "hack.PS1",
        "macro.vbs",
        "app.js",
        "panel.hta",
        "tool.jar",
        "shortcut.lnk",
        "link.url",
        "mac.webloc",
        "linux.desktop",
        "android.apk",
        "mac.dmg",
        "mac.pkg",
        "run.sh",
        "page.HTML",
        "page.htm",
        "doc.xhtml",
        "icon.svg",
        "icon.svgz",
        "feed.xml",
        "archive.mhtml",
    ] {
        assert!(has_dangerous_file_extension(bad), "must block {bad}");
    }

    for safe in [
        "photo.png",
        "photo.JPEG",
        "report.pdf",
        "clip.mp4",
        "voice.m4a",
        "notes.txt",
        "README",
    ] {
        assert!(!has_dangerous_file_extension(safe), "must allow {safe}");
    }

    let dir = tempdir().expect("tempdir");
    let p = dir.path().join("plain.bin");
    fs::write(&p, b"hello plain text").expect("write");
    let err = validate_decrypted_file_with_name_async(p, "evil.HTML.. ", "FILE".to_owned(), false)
        .await
        .expect_err("dangerous extension rejected");
    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
}

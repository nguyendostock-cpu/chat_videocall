//! Unit tests for `SEC-W53-H02` server markup/polyglot sniffing parity (`8 KiB`, BOMs, UTF-16, prologs).

use axum::http::{Method, StatusCode};
use serde_json::json;
use uuid::Uuid;

use chat_common::error::ErrorCode;
use chat_common::storage::ObjectStorage as _;

use super::super::magic_bytes::contains_dangerous_magic_or_markup;
use super::super::{
    MediaKindDto, MediaRepository as _, MediaUsageScope, validate_main_magic_bytes,
    validate_thumbnail_magic_bytes,
};
use super::fixtures::{
    TestResult, VALID_JPEG_BYTES, VALID_PNG_BYTES, build_local_harness, issue_token, send_authed,
    sha256_hex,
};

fn encode_utf16(text: &str, little_endian: bool, with_bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2 + 2);
    if with_bom {
        out.extend_from_slice(if little_endian {
            &[0xFF, 0xFE]
        } else {
            &[0xFE, 0xFF]
        });
    }
    for unit in text.encode_utf16() {
        let bytes = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        out.extend_from_slice(&bytes);
    }
    out
}

#[test]
fn blocks_padded_whitespace_comments_prologs_and_all_dangerous_tokens_within_8_kib() {
    // 1. > 512 bytes leading whitespace (4 KiB) + <svg>
    let mut padded_svg = vec![b' '; 4_096];
    padded_svg.extend_from_slice(b"\n\t<SVG onload=\"alert(1)\"></SVG>");
    assert!(contains_dangerous_magic_or_markup(&padded_svg));
    assert!(
        validate_main_magic_bytes(MediaKindDto::File, MediaUsageScope::Message, &padded_svg)
            .is_err()
    );

    // 2. Repeated leading HTML comments (> 5 KiB) + <script>
    let mut commented = b"<!-- first comment -->\r\n<!-- ".to_vec();
    commented.extend_from_slice(&vec![b'A'; 5_120]);
    commented.extend_from_slice(b" -->   \n<script>alert(1)</script>");
    assert!(contains_dangerous_magic_or_markup(&commented));

    // 3. UTF-8 BOM + repeated comments + <?xml ... ?> + <!DOCTYPE ...> + <svg>
    let mut bom_prologs = b"\xEF\xBB\xBF  <!-- c1 --><!-- c2 --><?xml version=\"1.0\"?>".to_vec();
    bom_prologs.extend_from_slice(b"<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\"><svg/>");
    assert!(contains_dangerous_magic_or_markup(&bom_prologs));

    // 4. All 14 dangerous tokens (mixed case)
    for token in [
        "<ScRiPt>alert(1)</script>",
        "<SvG onload=1>",
        "<HtMl><body>hi</body></html>",
        "<!DoCtYpE html>",
        "<?XmL version=\"1.0\"?><root/>",
        "<HeAd><title>x</title></head>",
        "<BoDy onload=1>",
        "<IfRaMe src=\"x\">",
        "<ObJeCt data=\"x\">",
        "<EmBeD src=\"x\">",
        "<MeTa http-equiv=\"refresh\">",
        "<ImG src=x onerror=1>",
        "<MaTh><mtext>x</mtext></math>",
        "click JaVaScRiPt:alert(1)",
    ] {
        assert!(
            contains_dangerous_magic_or_markup(token.as_bytes()),
            "expected dangerous markup to be blocked: {token}"
        );
    }
}

#[test]
fn blocks_utf16_le_be_with_or_without_bom_and_polyglot_payloads() {
    // UTF-16LE and UTF-16BE (both with and without BOM, plus comment/whitespace prefix)
    let samples = [
        encode_utf16("   <!-- pad --><svg onload=1>", true, true),
        encode_utf16("   <!-- pad --><script>alert(1)</script>", false, true),
        encode_utf16("<HTML><BODY>x</BODY></HTML>", true, false),
        encode_utf16("javascript:alert(1)", false, false),
        b"\xFF\xFE<script>alert(1)</script>".to_vec(),
    ];
    for (idx, sample) in samples.iter().enumerate() {
        assert!(
            contains_dangerous_magic_or_markup(sample),
            "UTF-16 sample #{idx} must be blocked"
        );
    }

    // Polyglot GIF + <script> and PNG + <svg>
    let mut gif_polyglot = b"GIF89a\x01\x00\x01\x00\x00\x00\x00".to_vec();
    gif_polyglot.extend_from_slice(b"/*<script>alert(1)</script>*/");
    assert!(contains_dangerous_magic_or_markup(&gif_polyglot));
    assert!(
        validate_main_magic_bytes(MediaKindDto::Image, MediaUsageScope::Message, &gif_polyglot)
            .is_err()
    );

    let mut png_polyglot = VALID_PNG_BYTES.to_vec();
    png_polyglot.extend_from_slice(b"<svg onload=alert(1)>");
    assert!(contains_dangerous_magic_or_markup(&png_polyglot));
    assert!(validate_thumbnail_magic_bytes(&png_polyglot).is_err());
}

#[test]
fn allows_valid_jpeg_png_webp_gif_pdf_mp4_without_false_positives() -> TestResult {
    let valid_webp: &[u8] = &[
        b'R', b'I', b'F', b'F', 0x1A, 0x00, 0x00, 0x00, b'W', b'E', b'B', b'P', b'V', b'P', b'8',
        b' ', 0x0E, 0x00, 0x00, 0x00, 0x30, 0x01, 0x00, 0x9D, 0x01, 0x2A, 0x01, 0x00, 0x01, 0x00,
    ];
    let valid_gif: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xFF\xFF\xFF!\xF9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
    let valid_pdf: &[u8] = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n%%EOF\n";
    let valid_mp4: &[u8] = &[
        0x00, 0x00, 0x00, 0x18, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm', 0x00, 0x00, 0x02,
        0x00, b'i', b's', b'o', b'm', b'i', b's', b'o', b'2',
    ];

    assert_eq!(
        validate_main_magic_bytes(
            MediaKindDto::Image,
            MediaUsageScope::Message,
            VALID_JPEG_BYTES
        )?,
        "image/jpeg"
    );
    assert_eq!(
        validate_main_magic_bytes(
            MediaKindDto::Image,
            MediaUsageScope::Message,
            VALID_PNG_BYTES
        )?,
        "image/png"
    );
    assert_eq!(
        validate_main_magic_bytes(MediaKindDto::Image, MediaUsageScope::Message, valid_webp)?,
        "image/webp"
    );
    assert_eq!(
        validate_main_magic_bytes(MediaKindDto::Image, MediaUsageScope::Message, valid_gif)?,
        "image/gif"
    );
    assert_eq!(
        validate_main_magic_bytes(MediaKindDto::File, MediaUsageScope::Message, valid_pdf)?,
        "application/pdf"
    );
    assert_eq!(
        validate_main_magic_bytes(MediaKindDto::Video, MediaUsageScope::Message, valid_mp4)?,
        "video/mp4"
    );
    assert_eq!(
        validate_main_magic_bytes(
            MediaKindDto::File,
            MediaUsageScope::Message,
            b"Quarterly meeting notes: Q4 revenue target met."
        )?,
        "text/plain"
    );
    Ok(())
}

#[tokio::test]
async fn complete_endpoint_rejects_and_deletes_4_kib_comment_padded_svg_file() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;

    let mut payload = b"<!-- ".to_vec();
    payload.extend_from_slice(&vec![b'x'; 4_096]);
    payload
        .extend_from_slice(b" --><svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"/>");

    let (st_pre, json_pre) = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        Some(json!({
            "usage_scope": "MESSAGE",
            "conversation_id": conv_id,
            "file_name": "notes.txt",
            "declared_size_bytes": payload.len(),
            "media_kind": "FILE",
            "sha256_hex": sha256_hex(&payload),
            "has_thumbnail": false
        })),
    )
    .await?;
    assert_eq!(st_pre, StatusCode::CREATED);
    let media_id = Uuid::parse_str(
        json_pre["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?,
    )?;
    let rec = harness
        .repo
        .get_media_object(media_id)
        .await?
        .ok_or_else(|| "missing record".to_owned())?;
    harness
        .local_fs
        .write_bytes(&rec.object_key, &payload)
        .await?;

    // Act
    let (st_comp, json_comp) = send_authed(
        &harness.app,
        Method::POST,
        &format!("/api/v1/media/{media_id}/complete"),
        &token,
        None,
    )
    .await?;

    // Assert
    assert_eq!(st_comp, StatusCode::BAD_REQUEST);
    assert_eq!(json_comp["error_code"], ErrorCode::InvalidInput.as_str());
    assert!(
        harness
            .local_fs
            .head_object(&rec.object_key)
            .await?
            .is_none()
    );
    Ok(())
}

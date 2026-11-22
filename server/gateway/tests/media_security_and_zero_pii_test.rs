//! Live PG18 + `MinIO` `AppSec` tests: Image Bomb dimension bounds (`> 8192x8192`), spoofed
//! HTML-in-PNG thumbnail Magic Bytes rejection (`410 MEDIA_EXPIRED`), and Zero-PII JSON logs
//! (`WP-11` Pillar 4).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::io;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tracing_subscriber::fmt::MakeWriter;

use common::{TestGateway, spawn_test_gateway};

const VALID_PNG_BYTES: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[derive(Clone, Default)]
struct LogCaptureBuf(Arc<Mutex<Vec<u8>>>);

struct VecGuardWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for VecGuardWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogCaptureBuf {
    type Writer = VecGuardWriter;

    fn make_writer(&'a self) -> Self::Writer {
        VecGuardWriter(Arc::clone(&self.0))
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

async fn upload_presigned_pair(
    gw: &TestGateway,
    presign: &Value,
    main_bytes: &[u8],
    thumb_bytes: &[u8],
) {
    for (url_key, hdr_key, bytes) in [
        ("upload_url", "required_headers", main_bytes),
        (
            "thumbnail_upload_url",
            "thumbnail_required_headers",
            thumb_bytes,
        ),
    ] {
        let mut req = gw.http.put(presign[url_key].as_str().unwrap());
        for (k, v) in presign[hdr_key].as_object().unwrap() {
            req = req.header(k.as_str(), v.as_str().unwrap());
        }
        assert!(
            req.body(bytes.to_vec())
                .send()
                .await
                .unwrap()
                .status()
                .is_success()
        );
    }
}

async fn verify_spoofed_thumbnail_rejected(gw: &TestGateway, token: &str, conv_id: &str) {
    let spoof_thumb = b"<!DOCTYPE html><script>alert('xss')</script>";
    let presign: Value = gw
        .http
        .post(format!("{}/api/v1/media/presign-upload", gw.base_url))
        .header("authorization", TestGateway::bearer(token))
        .json(&json!({
            "usage_scope": "MESSAGE",
            "conversation_id": conv_id,
            "file_name": "photo.png",
            "declared_size_bytes": VALID_PNG_BYTES.len(),
            "media_kind": "IMAGE",
            "sha256_hex": sha256_hex(VALID_PNG_BYTES),
            "width": 1,
            "height": 1,
            "has_thumbnail": true,
            "thumbnail_size_bytes": spoof_thumb.len(),
            "thumbnail_sha256_hex": sha256_hex(spoof_thumb)
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let media_id = presign["media_id"].as_str().unwrap();
    upload_presigned_pair(gw, &presign, VALID_PNG_BYTES, spoof_thumb).await;

    let comp = gw
        .http
        .post(format!("{}/api/v1/media/{media_id}/complete", gw.base_url))
        .header("authorization", TestGateway::bearer(token))
        .send()
        .await
        .unwrap();
    assert_eq!(comp.status(), 400);

    let dl_after = gw
        .http
        .get(format!(
            "{}/api/v1/media/{media_id}/download-url",
            gw.base_url
        ))
        .header("authorization", TestGateway::bearer(token))
        .send()
        .await
        .unwrap();
    assert_eq!(dl_after.status(), 410);
    let dl_err: Value = dl_after.json().await.unwrap();
    assert_eq!(dl_err["error_code"], json!("MEDIA_EXPIRED"));
}

#[tokio::test]
async fn media_rejects_oversized_dimensions_spoofed_thumbnail_and_logs_zero_pii() {
    // Arrange
    let log_buf = LogCaptureBuf::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(log_buf.clone())
        .finish();
    let dispatch = tracing::Dispatch::new(subscriber);

    let Some(gw) = spawn_test_gateway(true).await else {
        return;
    };
    let alice = {
        let _guard = tracing::dispatcher::set_default(&dispatch);
        gw.register_user("sec_pii").await
    };
    let bob = gw.register_user("sec_peer").await;
    let dm: Value = gw
        .http
        .post(format!("{}/api/v1/conversations", gw.base_url))
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .json(&json!({ "conv_type": "DIRECT", "member_user_ids": [bob.user_id] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let conv_id = dm["id"].as_str().unwrap();

    // Act 1: Image Bomb > 8192x8192 rejected at presign with 400 INVALID_INPUT
    let bomb_resp = gw
        .http
        .post(format!("{}/api/v1/media/presign-upload", gw.base_url))
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .json(&json!({
            "usage_scope": "MESSAGE",
            "conversation_id": conv_id,
            "file_name": "bomb.png",
            "declared_size_bytes": VALID_PNG_BYTES.len(),
            "media_kind": "IMAGE",
            "sha256_hex": sha256_hex(VALID_PNG_BYTES),
            "width": 8_193,
            "height": 100,
            "has_thumbnail": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bomb_resp.status(), 400);

    // Act 2: Spoofed HTML-in-PNG thumbnail rejected & purged on live MinIO
    verify_spoofed_thumbnail_rejected(&gw, &alice.access_token, conv_id).await;

    // Assert 3: Captured JSON logs contain 0% raw secrets or PII
    let logs = String::from_utf8(log_buf.0.lock().unwrap().clone()).unwrap();
    for secret in [
        alice.password.as_str(),
        alice.email.as_str(),
        alice.access_token.as_str(),
        alice.refresh_token.as_str(),
    ] {
        assert!(
            !logs.contains(secret),
            "Zero-PII violation: leaked secret in JSON log"
        );
    }
    gw.shutdown().await;
}

//! Live PG18 + `MinIO` S3 integration tests for Presigned URL Upload, Magic Bytes validation,
//! Download URL, Anti-IDOR & `LocalFsStorage` streaming fallback (`WP-09`, `US-012`, `G1-D2`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use common::{TestGateway, spawn_test_gateway};

/// Minimal valid 1x1 PNG binary payload (passes `infer` Magic Bytes check as `image/png`).
const VALID_PNG_BYTES: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

async fn presign_image(
    gw: &TestGateway,
    token: &str,
    scope: &str,
    conv_id: Option<&str>,
    file_name: &str,
    bytes: &[u8],
) -> Value {
    let resp = gw
        .http
        .post(format!("{}/api/v1/media/presign-upload", gw.base_url))
        .header("authorization", TestGateway::bearer(token))
        .json(&json!({
            "usage_scope": scope,
            "conversation_id": conv_id,
            "file_name": file_name,
            "declared_size_bytes": bytes.len(),
            "media_kind": "IMAGE",
            "sha256_hex": sha256_hex(bytes),
            "width": 1,
            "height": 1,
            "has_thumbnail": false
        }))
        .send()
        .await
        .expect("POST /media/presign-upload");
    assert_eq!(resp.status(), 201);
    resp.json().await.unwrap()
}

async fn complete_and_fetch_download_url(gw: &TestGateway, token: &str, media_id: &str) -> Value {
    let completed: Value = gw
        .http
        .post(format!("{}/api/v1/media/{media_id}/complete", gw.base_url))
        .header("authorization", TestGateway::bearer(token))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(completed["status"], json!("READY"));
    assert_eq!(completed["detected_mime"], json!("image/png"));
    completed
}

async fn get_download_url(gw: &TestGateway, token: &str, media_id: &str) -> (u16, Value) {
    let resp = gw
        .http
        .get(format!(
            "{}/api/v1/media/{media_id}/download-url",
            gw.base_url
        ))
        .header("authorization", TestGateway::bearer(token))
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap())
}

async fn put_presigned_bytes(gw: &TestGateway, presign: &Value, payload: &[u8]) {
    let mut put_req = gw.http.put(presign["upload_url"].as_str().unwrap());
    if let Some(headers) = presign["required_headers"].as_object() {
        for (k, v) in headers {
            if let Some(val) = v.as_str() {
                put_req = put_req.header(k.as_str(), val);
            }
        }
    }
    let put = put_req.body(payload.to_vec()).send().await.unwrap();
    let put_status = put.status();
    let put_body = put.text().await.unwrap_or_default();
    assert!(
        put_status.is_success(),
        "MinIO PUT failed: status={put_status}, body={put_body}"
    );
}

async fn verify_spoofed_html_rejected(gw: &TestGateway, token: &str, conv_id: &str) {
    let html_bytes = b"<!DOCTYPE html><html><script>alert(1)</script></html>";
    let presign = presign_image(gw, token, "MESSAGE", Some(conv_id), "evil.png", html_bytes).await;
    let spoof_id = presign["media_id"].as_str().unwrap();
    put_presigned_bytes(gw, &presign, html_bytes).await;

    let comp = gw
        .http
        .post(format!("{}/api/v1/media/{spoof_id}/complete", gw.base_url))
        .header("authorization", TestGateway::bearer(token))
        .send()
        .await
        .unwrap();
    assert_eq!(comp.status(), 400);
}

#[tokio::test]
async fn s3_minio_presign_upload_complete_download_and_magic_bytes_guard() {
    // Arrange
    let Some(gw) = spawn_test_gateway(true).await else {
        return;
    };
    assert!(gw.s3_enabled);
    let alice = gw.register_user("med_a").await;
    let bob = gw.register_user("med_b").await;
    let outsider = gw.register_user("med_x").await;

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

    // Act 1: Presign -> PUT MinIO -> Complete
    let presign = presign_image(
        &gw,
        &alice.access_token,
        "MESSAGE",
        Some(conv_id),
        "pixel.png",
        VALID_PNG_BYTES,
    )
    .await;
    assert_eq!(presign["storage_backend"], json!("S3_R2"));
    let media_id = presign["media_id"].as_str().unwrap();
    put_presigned_bytes(&gw, &presign, VALID_PNG_BYTES).await;
    let _ = complete_and_fetch_download_url(&gw, &alice.access_token, media_id).await;

    // Act 2: Member downloads exact bytes; outsider gets 403; spoofed HTML fails magic bytes
    let (dl_st, dl) = get_download_url(&gw, &bob.access_token, media_id).await;
    assert_eq!(dl_st, 200);
    let bytes = gw
        .http
        .get(dl["download_url"].as_str().unwrap())
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), VALID_PNG_BYTES);

    let (idor_st, _) = get_download_url(&gw, &outsider.access_token, media_id).await;
    assert_eq!(idor_st, 403);

    verify_spoofed_html_rejected(&gw, &alice.access_token, conv_id).await;
    gw.shutdown().await;
}

#[tokio::test]
async fn local_fs_storage_fallback_upload_complete_and_nosniff_stream() {
    // Arrange
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let alice = gw.register_user("lfs_a").await;
    let presign = presign_image(
        &gw,
        &alice.access_token,
        "AVATAR",
        None,
        "avatar.png",
        VALID_PNG_BYTES,
    )
    .await;
    assert_eq!(presign["storage_backend"], json!("LOCAL_FS"));
    let media_id = presign["media_id"].as_str().unwrap();

    // Act: PUT stream -> complete -> GET stream
    let put = gw
        .http
        .put(presign["upload_url"].as_str().unwrap())
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .body(VALID_PNG_BYTES.to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 200);
    let _ = complete_and_fetch_download_url(&gw, &alice.access_token, media_id).await;

    let (dl_st, dl) = get_download_url(&gw, &alice.access_token, media_id).await;
    assert_eq!(dl_st, 200);
    let stream = gw
        .http
        .get(dl["download_url"].as_str().unwrap())
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .send()
        .await
        .unwrap();

    // Assert
    assert_eq!(stream.status(), 200);
    assert_eq!(
        stream
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(stream.bytes().await.unwrap().as_ref(), VALID_PNG_BYTES);
    gw.shutdown().await;
}

//! Live PG18 integration tests for `SEC-G2-M01` body limits (`64 KiB` JSON vs `26 MiB` upload stream)
//! and `SEC-G2-M02` `POST /api/v1/reports` membership authorization (`WP-28a`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines
)]

mod common;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use uuid::Uuid;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload::Body;
use common::ws_client::WsConn;
use common::{TestGateway, spawn_test_gateway};

const VALID_PNG_BYTES: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

async fn cleanup_users_and_convs(pool: &sqlx::PgPool, conv_ids: &[Uuid], user_ids: &[Uuid]) {
    let _ = sqlx::query(
        "DELETE FROM abuse_reports WHERE reporter_id = ANY($1) OR target_user_id = ANY($1)",
    )
    .bind(user_ids)
    .execute(pool)
    .await;
    let _ = sqlx::query("DELETE FROM messages WHERE conversation_id = ANY($1)")
        .bind(conv_ids)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM media_objects WHERE owner_id = ANY($1)")
        .bind(user_ids)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM conversation_members WHERE conversation_id = ANY($1)")
        .bind(conv_ids)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM conversations WHERE id = ANY($1)")
        .bind(conv_ids)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM user_devices WHERE user_id = ANY($1)")
        .bind(user_ids)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM users WHERE id = ANY($1)")
        .bind(user_ids)
        .execute(pool)
        .await;
}

async fn assert_raw_413(
    base_url: &str,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body_bytes: &[u8],
    declared_len: usize,
) {
    let addr = base_url.strip_prefix("http://").unwrap();
    let mut tcp = TcpStream::connect(addr).await.unwrap();
    let auth = bearer
        .map(|tok| format!("Authorization: Bearer {tok}\r\n"))
        .unwrap_or_default();
    let ctype = if body_bytes.is_empty() {
        "application/octet-stream"
    } else {
        "application/json"
    };
    let hdr = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\n{auth}Content-Type: {ctype}\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
    );
    tcp.write_all(hdr.as_bytes()).await.unwrap();
    if !body_bytes.is_empty() {
        let _ = tcp.write_all(body_bytes).await;
    }
    let mut raw_resp = String::new();
    let _ = tcp.read_to_string(&mut raw_resp).await;
    assert!(
        raw_resp.starts_with("HTTP/1.1 413 "),
        "expected 413 response on {method} {path}, got: {raw_resp}"
    );
}

#[tokio::test]
async fn sec_g2_m01_enforces_64kib_json_cap_and_allows_media_upload_stream_up_to_26mib_live_pg() {
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let alice = gw.register_user("sec_m01").await;
    let oversized_pad = "A".repeat(70 * 1024);

    // 1. JSON endpoints reject > 64 KiB payloads with 413 Payload Too Large
    let login_body = serde_json::to_vec(&json!({
        "email": "x@example.test",
        "password": &oversized_pad
    }))
    .unwrap();
    assert_raw_413(
        &gw.base_url,
        "POST",
        "/api/v1/auth/login",
        None,
        &login_body,
        login_body.len(),
    )
    .await;

    let reports_body = serde_json::to_vec(&json!({
        "target_user_id": alice.user_id,
        "reason_code": "SPAM",
        "details": &oversized_pad
    }))
    .unwrap();
    assert_raw_413(
        &gw.base_url,
        "POST",
        "/api/v1/reports",
        Some(&alice.access_token),
        &reports_body,
        reports_body.len(),
    )
    .await;

    let conv_body = serde_json::to_vec(&json!({
        "conv_type": "GROUP",
        "title": &oversized_pad,
        "member_user_ids": []
    }))
    .unwrap();
    assert_raw_413(
        &gw.base_url,
        "POST",
        "/api/v1/conversations",
        Some(&alice.access_token),
        &conv_body,
        conv_body.len(),
    )
    .await;

    // 2. PUT /api/v1/media/{id}/upload-stream accepts > 64 KiB (128 KiB PNG) with 200 OK
    let mut big_png = Vec::with_capacity(128 * 1024);
    big_png.extend_from_slice(VALID_PNG_BYTES);
    big_png.resize(128 * 1024, 0);
    let sha_hex = hex::encode(Sha256::digest(&big_png));

    let presign = gw
        .http
        .post(format!("{}/api/v1/media/presign-upload", gw.base_url))
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .json(&json!({
            "usage_scope": "AVATAR",
            "conversation_id": null,
            "file_name": "big_avatar.png",
            "declared_size_bytes": big_png.len(),
            "media_kind": "IMAGE",
            "sha256_hex": sha_hex,
            "width": 1,
            "height": 1,
            "has_thumbnail": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(presign.status(), StatusCode::CREATED);
    let presign_json: Value = presign.json().await.unwrap();
    let upload_url = presign_json["upload_url"].as_str().unwrap();

    let put_ok = gw
        .http
        .put(upload_url)
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .body(big_png)
        .send()
        .await
        .unwrap();
    assert_eq!(put_ok.status(), StatusCode::OK);

    // 3. PUT /api/v1/media/{id}/upload-stream rejects > 26 MiB with 413 Payload Too Large
    let over_26_mib_len = 26 * 1024 * 1024 + 1;
    let req_path = upload_url.strip_prefix(&gw.base_url).unwrap();
    assert_raw_413(
        &gw.base_url,
        "PUT",
        req_path,
        Some(&alice.access_token),
        &[],
        over_26_mib_len,
    )
    .await;

    let pool = gw.running.state.pool.clone();
    cleanup_users_and_convs(&pool, &[], &[alice.user_id]).await;
    gw.shutdown().await;
}

#[tokio::test]
async fn sec_g2_m02_blocks_non_member_abuse_reports_on_conversation_and_message_live_pg() {
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let alice = gw.register_user("rep_a").await;
    let bob = gw.register_user("rep_b").await;
    let charlie = gw.register_user("rep_outsider").await;

    // 1. Alice and Bob create a group conversation and send one real message
    let conv_res = gw
        .http
        .post(format!("{}/api/v1/conversations", gw.base_url))
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .json(&json!({
            "conv_type": "GROUP",
            "title": "Private Abuse Test Room",
            "member_user_ids": [bob.user_id]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(conv_res.status(), StatusCode::CREATED);
    let conv_json: Value = conv_res.json().await.unwrap();
    let conv_id = Uuid::parse_str(
        conv_json["conversation"]["id"]
            .as_str()
            .or_else(|| conv_json["id"].as_str())
            .unwrap(),
    )
    .unwrap();

    let mut ws_a = WsConn::connect(
        std::sync::Arc::clone(&gw.running.state.ws_deps),
        &alice.access_token,
        alice.device_id,
        proto::Platform::Linux,
    )
    .await;
    let client_msg_id = Uuid::now_v7();
    ws_a.send(
        1,
        Body::SendMessageRequest(proto::SendMessageRequest {
            conversation_id: conv_id.to_string(),
            client_msg_id: client_msg_id.to_string(),
            msg_type: proto::MessageType::Text as i32,
            body_text: "hello report check".to_owned(),
            ..proto::SendMessageRequest::default()
        }),
    )
    .await;
    let mut msg_id_str = String::new();
    ws_a.wait(|_, b| match b {
        Body::SendMessageAck(ack) if ack.client_msg_id == client_msg_id.to_string() => {
            msg_id_str.clone_from(&ack.server_msg_id);
            true
        }
        _ => false,
    })
    .await;
    let msg_id = Uuid::parse_str(&msg_id_str).unwrap();
    ws_a.close().await;

    // 2. Non-member Charlie is blocked with 403 FORBIDDEN on conversation_id, message_id, and both
    for payload in [
        json!({ "target_user_id": alice.user_id, "conversation_id": conv_id, "reason_code": "SPAM" }),
        json!({ "target_user_id": alice.user_id, "message_id": msg_id, "reason_code": "SPAM" }),
        json!({ "conversation_id": conv_id, "message_id": msg_id, "reason_code": "HARASSMENT" }),
    ] {
        let denied = gw
            .http
            .post(format!("{}/api/v1/reports", gw.base_url))
            .header("authorization", TestGateway::bearer(&charlie.access_token))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    }

    let pool = gw.running.state.pool.clone();
    let outsider_rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM abuse_reports WHERE reporter_id = $1")
            .bind(charlie.user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(outsider_rows, 0);

    // 3. Real conversation member Bob succeeds with 201 CREATED
    let allowed = gw
        .http
        .post(format!("{}/api/v1/reports", gw.base_url))
        .header("authorization", TestGateway::bearer(&bob.access_token))
        .json(&json!({
            "target_user_id": alice.user_id,
            "conversation_id": conv_id,
            "message_id": msg_id,
            "reason_code": "SPAM",
            "details": "verified member report"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), StatusCode::CREATED);
    let created_json: Value = allowed.json().await.unwrap();
    assert_eq!(created_json["status"], json!("OPEN"));

    cleanup_users_and_convs(
        &pool,
        &[conv_id],
        &[alice.user_id, bob.user_id, charlie.user_id],
    )
    .await;
    gw.shutdown().await;
}

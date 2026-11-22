//! Live PG18 integration tests for `/healthz`, `/readyz`, loopback `/metrics`,
//! `admin_socket` commands (stats, kick, reset-password-token) & Graceful Drain (`WP-09`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use chat_gateway::admin_socket::handle_admin_stream;

use common::{TestGateway, TestUser, spawn_test_gateway};

async fn send_admin_http(gw: &TestGateway, method: &str, path: &str) -> (u16, Value) {
    let (mut client, server) = tokio::io::duplex(16 * 1024);
    let admin_state = std::sync::Arc::clone(&gw.running.state.admin_socket);
    let server_task = tokio::spawn(async move {
        handle_admin_stream(server, admin_state).await;
    });

    let raw_req = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
    client.write_all(raw_req.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();

    let mut response = String::new();
    client.read_to_string(&mut response).await.unwrap();
    server_task.await.unwrap();

    let (head, body) = response
        .split_once("\r\n\r\n")
        .expect("HTTP response separator");
    let status: u16 = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (
        status,
        serde_json::from_str(body).expect("parse admin JSON"),
    )
}

async fn verify_admin_reset_and_kick(gw: &TestGateway, user: &TestUser) {
    let (tok_st, tok_json) = send_admin_http(
        gw,
        "POST",
        &format!("/admin/v1/users/{}/reset-password-token", user.user_id),
    )
    .await;
    assert_eq!(tok_st, 200);
    let reset_token = tok_json["reset_token"].as_str().unwrap();

    let new_pw = "NewStr0ng!ResetPassword99";
    let reset_resp = gw
        .http
        .post(format!("{}/api/v1/auth/password/reset", gw.base_url))
        .json(&json!({ "reset_token": reset_token, "new_password": new_pw }))
        .send()
        .await
        .unwrap();
    assert_eq!(reset_resp.status(), 204);

    let relogin: Value = gw
        .http
        .post(format!("{}/api/v1/auth/login", gw.base_url))
        .json(&json!({
            "identifier": user.username,
            "password": new_pw,
            "device_id": null,
            "device_name": "Post-Reset Laptop",
            "platform": "LINUX",
            "app_version": "0.1.0-test"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let fresh_jwt = relogin["access_token"].as_str().unwrap();

    let (kick_st, kick_json) = send_admin_http(
        gw,
        "POST",
        &format!("/admin/v1/users/{}/kick", user.user_id),
    )
    .await;
    assert_eq!(kick_st, 200);
    assert!(kick_json["revoked_devices"].as_u64().unwrap() >= 1);

    // MED-W25-03: admin kick immediately invalidates JWT on public HTTP API
    let kicked_me = gw
        .http
        .get(format!("{}/api/v1/users/me", gw.base_url))
        .header("authorization", TestGateway::bearer(fresh_jwt))
        .send()
        .await
        .unwrap();
    assert_eq!(kicked_me.status(), 401);
    let err: Value = kicked_me.json().await.unwrap();
    assert_eq!(err["error_code"], json!("SESSION_REVOKED"));
}

#[tokio::test]
async fn probes_metrics_isolation_admin_socket_and_graceful_drain_live_pg() {
    // Arrange
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let user = gw.register_user("ops").await;

    // Act 1: Public probes vs isolated loopback /metrics
    let health = gw
        .http
        .get(format!("{}/healthz", gw.base_url))
        .send()
        .await
        .unwrap();
    let ready = gw
        .http
        .get(format!("{}/readyz", gw.base_url))
        .send()
        .await
        .unwrap();
    let pub_metrics = gw
        .http
        .get(format!("{}/metrics", gw.base_url))
        .send()
        .await
        .unwrap();
    let int_metrics = gw
        .http
        .get(format!("{}/metrics", gw.metrics_url))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);
    assert_eq!(ready.status(), 200);
    assert_eq!(pub_metrics.status(), 404);
    assert_eq!(int_metrics.status(), 200);

    // Act 2: Admin stats, reset-password-token, and kick cross-checking shared Moka cache
    let (stats_st, stats_json) = send_admin_http(&gw, "GET", "/admin/v1/stats").await;
    assert_eq!(stats_st, 200);
    assert_eq!(stats_json["is_draining"], json!(false));
    verify_admin_reset_and_kick(&gw, &user).await;

    // Act 3: Drain immediately flips /readyz to 503 Service Unavailable
    let _report = gw
        .running
        .state
        .ws_hub
        .initiate_drain("OPS_TEST_DRAIN", 1_000, 15_000, 25_000);
    let ready_draining = gw
        .http
        .get(format!("{}/readyz", gw.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(ready_draining.status(), 503);

    gw.shutdown().await;
}

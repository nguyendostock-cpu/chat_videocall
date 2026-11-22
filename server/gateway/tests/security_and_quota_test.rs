//! Live PG18 `AppSec` & Concurrency tests: WS+HTTP instant revocation (`<= 3s`), 50-way atomic
//! media quota (`<= 100 MiB/day`), and Argon2id `Semaphore(2)` login flood (`WP-11` Pillar 4).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::print_stdout
)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use chat_gateway::ws::{
    CURRENT_PROTOCOL_VERSION, WsFrameTransport, WsStreamFrame, codec, serve_websocket_session,
};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use common::{TestGateway, TestUser, spawn_test_gateway};

const SAMPLE_SHA256_BYTES: &[u8] = b"qa-atomic-quota-fixture";

struct PipeWsTransport {
    rx: mpsc::Receiver<WsStreamFrame>,
    tx: mpsc::Sender<WsStreamFrame>,
}

#[async_trait]
impl WsFrameTransport for PipeWsTransport {
    async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>> {
        self.rx.recv().await.map(Ok)
    }

    async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String> {
        self.tx.send(frame).await.map_err(|e| e.to_string())
    }
}

async fn connect_authenticated_ws(
    gw: &TestGateway,
    token: &str,
    device_id: &str,
) -> (mpsc::Receiver<WsStreamFrame>, tokio::task::JoinHandle<()>) {
    let (c2s_tx, c2s_rx) = mpsc::channel(32);
    let (s2c_tx, mut s2c_rx) = mpsc::channel(32);
    let mut transport = PipeWsTransport {
        rx: c2s_rx,
        tx: s2c_tx,
    };
    let deps = Arc::clone(&gw.running.state.ws_deps);
    let task = tokio::spawn(async move {
        serve_websocket_session(&mut transport, deps).await;
    });

    let hello = proto::WirePayload {
        body: Some(wire_payload::Body::ClientHello(proto::ClientHello {
            protocol_version: CURRENT_PROTOCOL_VERSION,
            access_token: token.to_owned(),
            device_id: device_id.to_owned(),
            platform: proto::Platform::Android as i32,
            app_version: "0.1.0-qa".to_owned(),
            supports_zstd: true,
            capabilities: Vec::new(),
        })),
    };
    c2s_tx
        .send(WsStreamFrame::Binary(
            codec::encode_envelope(1, 0, hello, false).unwrap(),
        ))
        .await
        .unwrap();
    let Some(WsStreamFrame::Binary(raw)) = s2c_rx.recv().await else {
        panic!("expected ServerHello binary frame");
    };
    assert!(matches!(
        codec::decode_envelope(&raw).unwrap().payload.body,
        Some(wire_payload::Body::ServerHello(_))
    ));
    std::mem::forget(c2s_tx);
    (s2c_rx, task)
}

async fn await_force_logout(s2c: &mut mpsc::Receiver<WsStreamFrame>) -> bool {
    while let Ok(Some(frame)) = tokio::time::timeout(Duration::from_secs(3), s2c.recv()).await {
        if let WsStreamFrame::Binary(bytes) = frame {
            let env = codec::decode_envelope(&bytes).unwrap();
            if matches!(
                env.payload.body,
                Some(wire_payload::Body::ForceLogout(ref fl))
                    if fl.code == proto::ErrorCode::SessionRevoked as i32
            ) {
                return true;
            }
        }
    }
    false
}

async fn assert_revoked_http(gw: &TestGateway, jwt: &str) {
    for url in [
        format!("{}/api/v1/users/me", gw.base_url),
        format!("{}/api/v1/conversations", gw.base_url),
    ] {
        let resp = gw
            .http
            .get(url)
            .header("authorization", TestGateway::bearer(jwt))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 401);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["error_code"], json!("SESSION_REVOKED"));
    }
}

#[tokio::test]
async fn revoking_device_blocks_both_live_ws_and_protected_http_within_3s() {
    // Arrange
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let user: TestUser = gw.register_user("rev_ws").await;
    let dev_b: Value = gw
        .http
        .post(format!("{}/api/v1/auth/login", gw.base_url))
        .header("x-real-ip", "198.51.100.21")
        .json(&json!({
            "identifier": user.username,
            "password": user.password,
            "device_id": null,
            "device_name": "Android B",
            "platform": "ANDROID",
            "app_version": "0.1.0-qa"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let dev_b_id = dev_b["device_id"].as_str().unwrap();
    let dev_b_jwt = dev_b["access_token"].as_str().unwrap();
    let (mut s2c, ws_task) = connect_authenticated_ws(&gw, dev_b_jwt, dev_b_id).await;

    // Act
    let t0 = Instant::now();
    let del = gw
        .http
        .delete(format!("{}/api/v1/devices/{dev_b_id}", gw.base_url))
        .header("authorization", TestGateway::bearer(&user.access_token))
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), 204);

    // Assert
    let got_force_logout = await_force_logout(&mut s2c).await;
    let revoke_ws_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    println!("[QA_REVOKE_WS] force_logout_ms={revoke_ws_ms:.2}");
    assert!(got_force_logout && revoke_ws_ms <= 3_000.0);
    assert_revoked_http(&gw, dev_b_jwt).await;
    let _ = tokio::time::timeout(Duration::from_secs(4), ws_task).await;
    gw.shutdown().await;
}

async fn fire_50_concurrent_presigns(gw: &TestGateway, token: &str, conv_id: &str) -> (u32, u32) {
    let digest = hex::encode(Sha256::digest(SAMPLE_SHA256_BYTES));
    let mut set = JoinSet::new();
    for idx in 0..50_u32 {
        let http = gw.http.clone();
        let url = format!("{}/api/v1/media/presign-upload", gw.base_url);
        let bearer = TestGateway::bearer(token);
        let cid = conv_id.to_owned();
        let sha = digest.clone();
        set.spawn(async move {
            let resp = http
                .post(url)
                .header("authorization", bearer)
                .json(&json!({
                    "usage_scope": "MESSAGE",
                    "conversation_id": cid,
                    "file_name": format!("chunk_{idx}.bin"),
                    "declared_size_bytes": 10_000_000_u64,
                    "media_kind": "FILE",
                    "sha256_hex": sha,
                    "has_thumbnail": false
                }))
                .send()
                .await
                .unwrap();
            (resp.status().as_u16(), resp.json::<Value>().await.unwrap())
        });
    }

    let (mut created_201, mut quota_429) = (0_u32, 0_u32);
    while let Some(joined) = set.join_next().await {
        let (status, body) = joined.unwrap();
        match status {
            201 => created_201 += 1,
            429 => {
                assert_eq!(body["error_code"], json!("QUOTA_EXCEEDED"));
                quota_429 += 1;
            }
            other => panic!("unexpected status {other}: {body}"),
        }
    }
    (created_201, quota_429)
}

#[tokio::test]
async fn fifty_concurrent_presign_uploads_enforce_atomic_100mib_daily_quota_live_http() {
    // Arrange
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let alice = gw.register_user("qta_a").await;
    let bob = gw.register_user("qta_b").await;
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

    // Act
    let (created_201, quota_429) =
        fire_50_concurrent_presigns(&gw, &alice.access_token, dm["id"].as_str().unwrap()).await;

    // Assert: 10 * 10,000,000 = 100,000,000 <= 104,857,600 B (100 MiB)
    let (used_bytes,): (i64,) =
        sqlx::query_as("SELECT used_bytes FROM user_media_quotas WHERE user_id = $1")
            .bind(alice.user_id)
            .fetch_one(&gw.running.state.pool)
            .await
            .unwrap();
    println!(
        "[QA_QUOTA_50] created_201={created_201} rejected_429={quota_429} used_bytes={used_bytes}"
    );
    assert_eq!((created_201, quota_429), (10, 40));
    assert!(used_bytes <= 104_857_600);
    gw.shutdown().await;
}

async fn run_argon2_flood_wave(gw: &TestGateway, victim: &TestUser) {
    let mut flood = JoinSet::new();
    for idx in 1..=30_u8 {
        let http = gw.http.clone();
        let url = format!("{}/api/v1/auth/login", gw.base_url);
        let uname = victim.username.clone();
        let pw = victim.password.clone();
        flood.spawn(async move {
            http.post(url)
                .header("x-real-ip", format!("198.51.100.{idx}"))
                .json(&json!({
                    "identifier": uname,
                    "password": pw,
                    "device_id": null,
                    "device_name": format!("Flood {idx}"),
                    "platform": "LINUX",
                    "app_version": "0.1.0"
                }))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        });
    }
    while let Some(res) = flood.join_next().await {
        let st = res.unwrap();
        assert!(
            matches!(st, 200 | 503),
            "unexpected login flood status: {st}"
        );
    }
}

#[tokio::test]
async fn argon2_semaphore_2_survives_login_flood_and_enforces_progressive_lockout() {
    // Arrange
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let victim = gw.register_user("fl_vic").await;

    // Act 1: 30 concurrent logins under Argon2id Semaphore(2)
    run_argon2_flood_wave(&gw, &victim).await;
    let t_health = Instant::now();
    let health = gw
        .http
        .get(format!("{}/healthz", gw.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);
    assert!(t_health.elapsed().as_millis() < 50);

    // Act 2: 6 wrong passwords from distinct IPs trigger progressive lockout (`429 RATE_LIMITED`)
    let lock_user = gw.register_user("lck_u").await;
    let mut sixth_status = 0_u16;
    for attempt in 1..=6_u8 {
        sixth_status = gw
            .http
            .post(format!("{}/api/v1/auth/login", gw.base_url))
            .header("x-real-ip", format!("203.0.113.{attempt}"))
            .json(&json!({
                "identifier": lock_user.username,
                "password": "WrongPassword!999999",
                "device_id": null,
                "device_name": "Attacker",
                "platform": "WINDOWS",
                "app_version": "0.1.0"
            }))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16();
    }
    assert_eq!(sixth_status, 429);
    gw.shutdown().await;
}

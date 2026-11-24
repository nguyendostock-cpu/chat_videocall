//! Live PG18 integration tests for Phase 4 E2EE (`PreKey` bundles, Ed25519 SPK verify, atomic OPK
//! `FOR UPDATE SKIP LOCKED`, bidirectional blocks, Sender Keys, ciphertext WS send) and Zero-PII
//! Remote Client Telemetry (`POST /api/v1/telemetry/client-events`, `US-033`, `US-043`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use chat_proto::v1::{self as proto, wire_payload::Body};
use chrono::Utc;
use ed25519_dalek::{Signer as _, SigningKey};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

use chat_gateway::app::{RunningGateway, run_migrations};
use chat_gateway::state::{AppState, GatewayConfig};

use common::ws_client::WsConn;
use common::{TestGateway, database_url_from_env, require_live_services};

struct LiveGw {
    running: RunningGateway,
    http: Client,
    base_url: String,
    _dir: TempDir,
}

async fn spawn_gw(db_url: &str) -> LiveGw {
    let pool = PgPoolOptions::new()
        .max_connections(12)
        .connect(db_url)
        .await
        .unwrap();
    run_migrations(&pool).await.unwrap();
    let dir = TempDir::new().unwrap();
    let hl = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ml = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = hl.local_addr().unwrap();
    let mut cfg = GatewayConfig::for_testing(db_url, dir.path().to_path_buf());
    cfg.public_base_url = format!("http://{addr}");
    cfg.telemetry.enabled = true;
    let st = AppState::build(pool, &cfg).await.unwrap();
    let _ = st.ttl_gc.run_cycle().await;
    let running = RunningGateway::start(st, &cfg, hl, ml, false, false)
        .await
        .unwrap();
    let http = Client::builder().no_proxy().build().unwrap();
    LiveGw {
        running,
        http,
        base_url: cfg.public_base_url,
        _dir: dir,
    }
}

async fn reg(gw: &LiveGw, prefix: &str) -> (Uuid, Uuid, String) {
    let suffix = &Uuid::now_v7().simple().to_string()[20..];
    let uname = format!("{prefix}_{suffix}");
    let body = json!({"username":uname,"email":format!("{uname}@e2ee.test"),"password":format!("Str0ng!P_{suffix}"),
        "display_name":prefix,"device_name":"E2EE","platform":"LINUX","app_version":"0.4.0","invite_code":null});
    let resp = gw
        .http
        .post(format!("{}/api/v1/auth/register", gw.base_url))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);
    let val: Value = resp.json().await.unwrap();
    let uid = Uuid::parse_str(val["user"]["id"].as_str().unwrap()).unwrap();
    let did = Uuid::parse_str(val["device_id"].as_str().unwrap()).unwrap();
    (uid, did, val["access_token"].as_str().unwrap().to_owned())
}

fn signed_bundle(seed: u8, spk_id: u32, opks: std::ops::Range<u32>) -> Value {
    let sk = SigningKey::from_bytes(&[seed; 32]);
    let spk = [seed.wrapping_add(7); 32];
    let mut msg = Vec::from(&b"chat-e2ee-v1-signed-prekey"[..]);
    msg.extend_from_slice(&spk_id.to_be_bytes());
    msg.extend_from_slice(&spk);
    let sig = sk.sign(&msg).to_bytes();
    let list: Vec<Value> = opks
        .map(|id| {
            let mut k = [0_u8; 32];
            k[..4].copy_from_slice(&id.to_be_bytes());
            json!({"key_id": id, "public_key_b64": STANDARD.encode(k)})
        })
        .collect();
    json!({
        "identity_key_pub_b64": STANDARD.encode(sk.verifying_key().to_bytes()),
        "identity_dh_pub_b64": STANDARD.encode([seed.wrapping_add(3); 32]),
        "registration_id": 4242,
        "signed_prekey": {"key_id": spk_id, "public_key_b64": STANDARD.encode(spk), "signature_b64": STANDARD.encode(sig)},
        "one_time_prekeys": list,
    })
}

async fn api(gw: &LiveGw, m: Method, p: &str, tok: &str, body: Option<Value>) -> (u16, Value) {
    let url = format!("{}{p}", gw.base_url);
    let mut req = gw
        .http
        .request(m, url)
        .header("authorization", TestGateway::bearer(tok));
    if let Some(v) = body {
        req = req.json(&v);
    }
    let r = req.send().await.unwrap();
    let st = r.status().as_u16();
    (st, r.json().await.unwrap_or_else(|_| json!({})))
}

async fn verify_prekeys(gw: &LiveGw, bob: Uuid, a_tok: &str, b_tok: &str, c_tok: &str) {
    let p = "/api/v1/e2ee/keys/prekey-bundle";
    let mut bad = signed_bundle(21, 1, 1..3);
    bad["signed_prekey"]["signature_b64"] = json!(STANDARD.encode([0xAA; 64]));
    assert_eq!(api(gw, Method::PUT, p, b_tok, Some(bad)).await.0, 400);

    let (s1, b1) = api(
        gw,
        Method::PUT,
        p,
        b_tok,
        Some(signed_bundle(21, 1, 1..101)),
    )
    .await;
    assert_eq!((s1, b1["identity_key_version"].as_u64()), (200, Some(1)));

    let (s2, b2) = api(
        gw,
        Method::PUT,
        p,
        b_tok,
        Some(signed_bundle(25, 2, 101..201)),
    )
    .await;
    let v2 = b2["identity_key_version"].as_u64();
    let n2 = b2["available_one_time_prekeys"].as_u64();
    assert_eq!((s2, v2, n2), (200, Some(2), Some(200)));

    let (s3, b3) = api(
        gw,
        Method::PUT,
        p,
        b_tok,
        Some(signed_bundle(25, 2, 201..202)),
    )
    .await;
    assert_eq!(
        (s3, b3["error_code"].as_str()),
        (429, Some("QUOTA_EXCEEDED"))
    );

    let sql = "SELECT COUNT(*) FROM audit_logs WHERE actor_user_id=$1 AND action='E2EE_IDENTITY_KEY_CHANGED'";
    let (hits,): (i64,) = sqlx::query_as(sql)
        .bind(bob)
        .fetch_one(&gw.running.state.pool)
        .await
        .unwrap();
    assert!(hits >= 1);

    let gp = format!("/api/v1/e2ee/users/{bob}/prekey-bundle");
    let ((_, r1), (_, r2)) = tokio::join!(
        api(gw, Method::GET, &gp, a_tok, None),
        api(gw, Method::GET, &gp, c_tok, None)
    );
    let k1 = r1["devices"][0]["one_time_prekey"]["key_id"]
        .as_u64()
        .unwrap();
    let k2 = r2["devices"][0]["one_time_prekey"]["key_id"]
        .as_u64()
        .unwrap();
    assert_ne!(k1, k2);
}

async fn setup_e2ee_conv(
    gw: &LiveGw,
    a_tok: &str,
    bob: &(Uuid, Uuid, String),
    carol: Uuid,
) -> Uuid {
    let body = json!({"conv_type": "DIRECT", "member_user_ids": [bob.0]});
    let (sc, cv) = api(gw, Method::POST, "/api/v1/conversations", a_tok, Some(body)).await;
    assert_eq!(sc, 201);
    let cid = Uuid::parse_str(cv["id"].as_str().unwrap()).unwrap();
    let sk = format!("/api/v1/e2ee/conversations/{cid}/sender-keys");
    let bad = json!({"key_generation":1,"sframe_epoch":1,"enable_e2ee":true,"enable_sframe":false,
        "distributions":[{"recipient_user_id":carol,"recipient_device_id":bob.1,"encrypted_sender_key_b64":STANDARD.encode(b"bad")}]});
    assert_eq!(api(gw, Method::POST, &sk, a_tok, Some(bad)).await.0, 403);
    let ok = json!({"key_generation":1,"sframe_epoch":3,"enable_e2ee":true,"enable_sframe":true,
        "distributions":[{"recipient_user_id":bob.0,"recipient_device_id":bob.1,"encrypted_sender_key_b64":STANDARD.encode(b"skd-bob")}]});
    assert_eq!(api(gw, Method::POST, &sk, a_tok, Some(ok)).await.0, 201);
    let (_, got) = api(
        gw,
        Method::GET,
        &format!("{sk}?since_id=0&limit=50"),
        &bob.2,
        None,
    )
    .await;
    assert_eq!(
        (
            got["e2ee_enabled"].as_bool(),
            got["current_sframe_epoch"].as_u64()
        ),
        (Some(true), Some(3))
    );
    assert_eq!(got["distributions"].as_array().unwrap().len(), 1);
    cid
}

async fn verify_ws_ciphertext(gw: &LiveGw, cid: Uuid, alice: &(Uuid, Uuid, String)) {
    let deps = Arc::clone(&gw.running.state.ws_deps);
    let mut ws = WsConn::connect(deps, &alice.2, alice.1, proto::Platform::Linux).await;
    let plain = proto::SendMessageRequest {
        conversation_id: cid.to_string(),
        client_msg_id: Uuid::now_v7().to_string(),
        msg_type: proto::MessageType::Text as i32,
        body_text: "forbidden plaintext".to_owned(),
        ..Default::default()
    };
    ws.send(1, Body::SendMessageRequest(plain)).await;
    ws.wait(
        |_, b| matches!(b, Body::ErrorFrame(e) if e.code == proto::ErrorCode::InvalidInput as i32),
    )
    .await;

    let media_caption = proto::SendMessageRequest {
        conversation_id: cid.to_string(),
        client_msg_id: Uuid::now_v7().to_string(),
        msg_type: proto::MessageType::Media as i32,
        media_id: Uuid::now_v7().to_string(),
        body_text: "forbidden plaintext media caption".to_owned(),
        ..Default::default()
    };
    ws.send(2, Body::SendMessageRequest(media_caption)).await;
    ws.wait(
        |_, b| matches!(b, Body::ErrorFrame(e) if e.code == proto::ErrorCode::InvalidInput as i32),
    )
    .await;

    let ct = b"X3DH_V1_OPAQUE_CIPHERTEXT_PAYLOAD".to_vec();
    let enc = proto::SendMessageRequest {
        conversation_id: cid.to_string(),
        client_msg_id: Uuid::now_v7().to_string(),
        msg_type: proto::MessageType::Text as i32,
        body_text: String::new(),
        e2ee_ciphertext: ct.clone(),
        ..Default::default()
    };
    ws.send(3, Body::SendMessageRequest(enc)).await;
    let mut seq = 0_u64;
    ws.wait(|_, b| matches!(b, Body::SendMessageAck(a) if { seq = a.seq_id; true }))
        .await;
    ws.close().await;

    let sql =
        "SELECT body_text, e2ee_ciphertext FROM messages WHERE conversation_id=$1 AND seq_id=$2";
    let (body, got_ct): (Option<String>, Option<Vec<u8>>) = sqlx::query_as(sql)
        .bind(cid)
        .bind(i64::try_from(seq).unwrap())
        .fetch_one(&gw.running.state.pool)
        .await
        .unwrap();
    assert!(body.is_none());
    assert_eq!(got_ct.as_deref(), Some(ct.as_slice()));
}

async fn verify_block_and_telemetry(gw: &LiveGw, alice: Uuid, a_tok: &str, bob: Uuid, b_tok: &str) {
    let blk = json!({"blocked_user_id": alice});
    assert!(
        api(gw, Method::POST, "/api/v1/users/blocks", b_tok, Some(blk))
            .await
            .0
            < 300
    );
    let bp = format!("/api/v1/e2ee/users/{bob}/prekey-bundle");
    assert_eq!(api(gw, Method::GET, &bp, a_tok, None).await.0, 403);

    let now_ms = Utc::now().timestamp_millis();
    let ver = format!("0.4.{}", &Uuid::now_v7().simple().to_string()[26..]);
    let tp = "/api/v1/telemetry/client-events";
    let pii = json!({"schema_version":1,"sample_rate_bps":1000,"platform":"LINUX","app_version":ver,
        "region_hint":"ap-southeast","transport_mode":"WSS_FALLBACK","user_id":alice,
        "events":[{"event_kind":"COLD_START","recorded_at_ms":now_ms,"cold_start_ms":300}]});
    assert_eq!(api(gw, Method::POST, tp, a_tok, Some(pii)).await.0, 400);

    let ok = json!({"schema_version":1,"sample_rate_bps":1000,"platform":"LINUX","app_version":ver,
        "region_hint":"ap-southeast","transport_mode":"WSS_FALLBACK","events":[
            {"event_kind":"COLD_START","recorded_at_ms":now_ms,"cold_start_ms":310},
            {"event_kind":"TRANSPORT_FALLBACK","recorded_at_ms":now_ms,"quic_fallback_ms":1400,"smart_heartbeat_secs":300}]});
    let (st, tb) = api(gw, Method::POST, tp, a_tok, Some(ok)).await;
    assert_eq!(
        (
            st,
            tb["accepted_count"].as_u64(),
            tb["dropped_count"].as_u64()
        ),
        (202, Some(2), Some(0))
    );

    let sql = "SELECT COUNT(*) FROM telemetry_client_events WHERE app_version=$1";
    let deadline = tokio::time::Instant::now() + Duration::from_millis(2_000);
    let cnt = loop {
        let (found,): (i64,) = sqlx::query_as(sql)
            .bind(&ver)
            .fetch_one(&gw.running.state.pool)
            .await
            .unwrap();
        if found == 2 || tokio::time::Instant::now() >= deadline {
            break found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(cnt, 2);
}

#[tokio::test]
async fn e2ee_prekeys_sender_keys_ciphertext_ws_and_zero_pii_telemetry_live_pg18() {
    let Some(db_url) = database_url_from_env() else {
        assert!(
            !require_live_services(),
            "TEST_REQUIRE_LIVE_DB=1 requires DATABASE_URL"
        );
        return;
    };
    let gw = spawn_gw(&db_url).await;
    let (alice, bob, carol) = (
        reg(&gw, "e2ee_a").await,
        reg(&gw, "e2ee_b").await,
        reg(&gw, "e2ee_c").await,
    );
    verify_prekeys(&gw, bob.0, &alice.2, &bob.2, &carol.2).await;
    let cid = setup_e2ee_conv(&gw, &alice.2, &bob, carol.0).await;
    verify_ws_ciphertext(&gw, cid, &alice).await;
    verify_block_and_telemetry(&gw, alice.0, &alice.2, bob.0, &bob.2).await;
    let _ = gw.running.shutdown("TEST_DONE").await;
}

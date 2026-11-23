//! Live PG18 integration tests for 1-1 P2P Call Signaling & Push Dispatcher (`WP-19a`, `US-017`, `US-006`):
//! Glare (`Uuid(a) < Uuid(b)`), `CallBusy`, multi-device `CallAnswer` (`CallAnsweredElsewhere` + push cancel),
//! `45s` ring timeout (`FixedClock` -> `CallTimeout` + `MESSAGE_TYPE_CALL_EVENT`), and `user_blocks` push block.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, Uri},
    routing::post,
};
use chrono::Utc;
use reqwest::{Client, Method};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tempfile::TempDir;
use tokio::{net::TcpListener, sync::Mutex};
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_gateway::app::{RunningGateway, run_migrations};
use chat_gateway::push::{CallPushMediaKind, IncomingCallPushRequest};
use chat_gateway::state::{AppState, GatewayConfig};
use chat_proto::v1::{self as proto, wire_payload::Body};
use common::ws_client::WsConn;
use common::{database_url_from_env, require_live_services};

type PushLog = Arc<Mutex<Vec<(String, Value)>>>;
type User = (Uuid, Uuid, String);

struct Env {
    running: RunningGateway,
    http: Client,
    clock: Arc<FixedClock>,
    pushes: PushLog,
    mock_task: tokio::task::JoinHandle<()>,
    _dir: TempDir,
}

impl Env {
    async fn api(&self, m: Method, p: &str, tok: Option<&str>, body: Value) -> Value {
        let url = format!("http://{}{p}", self.running.http_addr);
        let mut req = self.http.request(m, url).json(&body);
        if let Some(t) = tok {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        let resp = req.send().await.unwrap();
        assert!(resp.status().is_success(), "{p} -> {}", resp.status());
        if resp.status() == StatusCode::NO_CONTENT {
            Value::Null
        } else {
            resp.json().await.unwrap()
        }
    }

    async fn connect_ws(&self, u: &User, plat: proto::Platform) -> WsConn {
        WsConn::connect(Arc::clone(&self.running.state.ws_deps), &u.2, u.1, plat).await
    }
}

fn id_of(v: &Value) -> Uuid {
    Uuid::parse_str(v.as_str().unwrap()).unwrap()
}

async fn rec_push(State(log): State<PushLog>, uri: Uri, Json(body): Json<Value>) -> StatusCode {
    let tag = if uri.path().starts_with("/fcm") {
        "fcm"
    } else {
        "apns"
    };
    log.lock().await.push((tag.into(), body));
    StatusCode::OK
}

async fn wait_pushes(log: &PushLog, min: usize) -> Vec<(String, Value)> {
    for _ in 0..100 {
        let snap = log.lock().await.clone();
        if snap.len() >= min {
            return snap;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    log.lock().await.clone()
}

async fn open_pg() -> Option<(String, sqlx::PgPool)> {
    let Some(url) = database_url_from_env() else {
        assert!(!require_live_services(), "DATABASE_URL required");
        return None;
    };
    let opts = PgPoolOptions::new()
        .max_connections(12)
        .acquire_timeout(Duration::from_secs(10));
    let Ok(pool) = opts.connect(&url).await else {
        assert!(!require_live_services(), "PG18 unreachable");
        return None;
    };
    run_migrations(&pool).await.unwrap();
    Some((url, pool))
}

async fn spawn_env() -> Option<Env> {
    let (db_url, pool) = open_pg().await?;
    let pushes: PushLog = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/3/device/{t}", post(rec_push))
        .route("/fcm/send", post(rec_push))
        .with_state(Arc::clone(&pushes));
    let mock_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let met_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mock_addr, http_addr) = (mock_l.local_addr().unwrap(), http_l.local_addr().unwrap());
    let mock_task = tokio::spawn(async move {
        let _ = axum::serve(mock_l, app).await;
    });
    let dir = TempDir::new().unwrap();
    let mut cfg = GatewayConfig::for_testing(db_url, dir.path().to_path_buf());
    cfg.public_base_url = format!("http://{http_addr}");
    cfg.graceful_shutdown_timeout = Duration::from_secs(2);
    cfg.push.apns_push_endpoint = Some(format!("http://{mock_addr}"));
    cfg.push.apns_voip_topic = Some("com.chat.app.voip".into());
    cfg.push.fcm_push_endpoint = Some(format!("http://{mock_addr}/fcm/send"));
    let clock = Arc::new(FixedClock::new(Utc::now()));
    let dyn_clk = Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>;
    let state = AppState::build_with_clock(pool, &cfg, dyn_clk, true)
        .await
        .unwrap();
    let _ = state.ttl_gc.run_cycle().await;
    let running = RunningGateway::start(state, &cfg, http_l, met_l, false, false)
        .await
        .unwrap();
    let http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    Some(Env {
        running,
        http,
        clock,
        pushes,
        mock_task,
        _dir: dir,
    })
}

async fn reg(env: &Env, pfx: &str, plat: &str) -> (User, String, String) {
    let s = &Uuid::now_v7().simple().to_string()[20..];
    let (u, pw) = (format!("{pfx}_{s}"), format!("Str0ng!Pass_{s}"));
    let body = json!({
        "username": u, "email": format!("{u}@example.test"), "password": pw, "display_name": pfx,
        "device_name": plat, "platform": plat, "app_version": "0.2.0", "invite_code": null
    });
    let r = env
        .api(Method::POST, "/api/v1/auth/register", None, body)
        .await;
    let user = (
        id_of(&r["user"]["id"]),
        id_of(&r["device_id"]),
        r["access_token"].as_str().unwrap().into(),
    );
    (user, u, pw)
}

fn invite(id: &str, conv: Uuid) -> Body {
    Body::CallInvite(proto::CallInvite {
        call_id: id.into(),
        conversation_id: conv.to_string(),
        media_kind: proto::CallMediaKind::Video as i32,
        sdp_offer: "v=0\r\no=- 1 1 IN IP4 127.0.0.1".into(),
        ..proto::CallInvite::default()
    })
}

async fn verify_glare(ws_lo: &mut WsConn, ws_hi: &mut WsConn, dm: Uuid) {
    ws_hi.send(10, invite("c_hi", dm)).await;
    ws_lo.expect_call("invite", "c_hi", "").await;
    ws_lo.send(11, invite("c_lo", dm)).await;
    ws_hi.expect_call("cancel", "c_hi", "GLARE_LOST").await;
    ws_hi.expect_call("invite", "c_lo", "").await;
    let cancel = proto::CallCancel {
        call_id: "c_lo".into(),
        reason: "CANCELED".into(),
    };
    ws_lo.send(12, Body::CallCancel(cancel)).await;
    ws_hi.expect_call("cancel", "c_lo", "").await;
}

async fn verify_ring_and_busy(env: &Env, alice_dm: Uuid, charlie_dm: Uuid, ws: &mut [WsConn; 4]) {
    env.pushes.lock().await.clear();
    ws[0].send(20, invite("c_multi", alice_dm)).await;
    ws[1].expect_call("invite", "c_multi", "").await;
    ws[2].expect_call("invite", "c_multi", "").await;
    assert_eq!(wait_pushes(&env.pushes, 2).await.len(), 2);
    ws[3].send(21, invite("c_busy", charlie_dm)).await;
    ws[3].expect_call("busy", "c_busy", "").await;
}

async fn verify_answer_and_hangup(env: &Env, ios_dev: Uuid, ws: &mut [WsConn; 4]) {
    env.pushes.lock().await.clear();
    let ans = proto::CallAnswer {
        call_id: "c_multi".into(),
        callee_device_id: String::new(),
        sdp_answer: "v=0 ans".into(),
    };
    ws[1].send(22, Body::CallAnswer(ans)).await;
    ws[0].expect_call("answer", "c_multi", "").await;
    ws[2]
        .expect_call("elsewhere", "c_multi", &ios_dev.to_string())
        .await;
    // BLK-G3-P2-01 negative assertion: winning device bob_d1 (ws[1]) MUST NOT receive CallAnsweredElsewhere.
    ws[1].send(220, Body::Ping(proto::Ping { seq: 220 })).await;
    ws[1]
        .wait(|cid, b| {
            assert!(
                !matches!(b, Body::CallAnsweredElsewhere(_)),
                "winning device must not receive CallAnsweredElsewhere echo"
            );
            cid == 220 && matches!(b, Body::Pong(p) if p.seq == 220)
        })
        .await;
    let cancels = wait_pushes(&env.pushes, 1).await;
    assert!(
        cancels.len() == 1
            && cancels[0].0 == "fcm"
            && cancels[0].1["message"]["data"]["type"] == json!("call_answered_elsewhere")
    );
    let hup = proto::CallHangup {
        call_id: "c_multi".into(),
        reason: "NORMAL".into(),
    };
    ws[0].send(23, Body::CallHangup(hup)).await;
    ws[1].expect_call("hangup", "c_multi", "").await;
}

async fn verify_reject_excludes_actor(alice_dm: Uuid, ws: &mut [WsConn; 4]) {
    ws[0].send(24, invite("c_rej_excl", alice_dm)).await;
    ws[1].expect_call("invite", "c_rej_excl", "").await;
    ws[2].expect_call("invite", "c_rej_excl", "").await;
    let rej = proto::CallReject {
        call_id: "c_rej_excl".into(),
        reason: "DECLINED".into(),
    };
    ws[1].send(25, Body::CallReject(rej)).await;
    ws[0]
        .wait(|_, b| matches!(b, Body::CallReject(r) if r.call_id == "c_rej_excl"))
        .await;
    ws[2].expect_call("cancel", "c_rej_excl", "DECLINED").await;
    // BLK-G3-P2-01 negative assertion: rejecting device bob_d1 (ws[1]) must NOT receive CallReject/CallCancel echo.
    ws[1].send(221, Body::Ping(proto::Ping { seq: 221 })).await;
    ws[1]
        .wait(|cid, b| {
            assert!(
                !matches!(
                    b,
                    Body::CallReject(r) if r.call_id == "c_rej_excl"
                ) && !matches!(
                    b,
                    Body::CallCancel(c) if c.call_id == "c_rej_excl"
                ),
                "rejecting device must not receive CallReject or sibling CallCancel echo"
            );
            cid == 221 && matches!(b, Body::Pong(p) if p.seq == 221)
        })
        .await;
}

async fn verify_timeout_45s(env: &Env, alice_dm: Uuid, ws: &mut [WsConn; 4]) {
    ws[0].send(30, invite("c_to45", alice_dm)).await;
    ws[1].expect_call("invite", "c_to45", "").await;
    env.clock.advance_secs(46);
    ws[0].expect_call("timeout", "c_to45", "").await;
    ws[0]
        .wait(|_, b| {
            matches!(b, Body::MessageDeliver(d) if d.message.as_ref().is_some_and(|m| {
                m.msg_type == proto::MessageType::CallEvent as i32
                    && m.seq_id >= 1
                    && m.body_text.contains("c_to45")
            }))
        })
        .await;
    let (seq, meta): (i64, Value) = sqlx::query_as(
        "SELECT seq_id, metadata_json FROM messages WHERE conversation_id = $1 AND msg_type = 'CALL_EVENT' AND metadata_json->>'call_id' = $2",
    )
    .bind(alice_dm)
    .bind("c_to45")
    .fetch_one(&env.running.state.pool)
    .await
    .unwrap();
    assert!(seq >= 1 && meta["outcome"] == json!("missed"));
}

async fn verify_block_push(
    env: &Env,
    alice: &User,
    bob: &User,
    alice_dm: Uuid,
    ws: &mut [WsConn; 4],
) {
    let _ = env
        .api(
            Method::POST,
            "/api/v1/users/blocks",
            Some(&bob.2),
            json!({"blocked_user_id": alice.0}),
        )
        .await;
    env.pushes.lock().await.clear();
    ws[0].send(40, invite("c_blk", alice_dm)).await;
    ws[0]
        .wait(|cid, b| {
            cid == 40
                && matches!(b, Body::ErrorFrame(ef) if ef.code == proto::ErrorCode::Forbidden as i32)
        })
        .await;
    let req = IncomingCallPushRequest {
        call_id: "c_blk_push".into(),
        conversation_id: alice_dm,
        caller_user_id: alice.0,
        caller_display_name: "Alice".into(),
        recipient_user_id: bob.0,
        media_kind: CallPushMediaKind::Video,
        created_at_ms: env.clock.now_unix_millis(),
    };
    let rep = env.running.state.push.dispatch_incoming_call(&req).await;
    assert!(rep.blocked_by_user_block && rep.attempted == 0 && env.pushes.lock().await.is_empty());
}

async fn setup_users_and_dms(env: &Env) -> (User, User, User, User, Uuid, Uuid) {
    let ((alice, _, _), (bob_ios, u, pw), (charlie, _, _)) = (
        reg(env, "sig_a", "LINUX").await,
        reg(env, "sig_b", "IOS").await,
        reg(env, "sig_c", "LINUX").await,
    );
    let login = json!({"identifier": u, "password": pw, "device_name": "ANDROID", "platform": "ANDROID", "app_version": "0.2.0"});
    let r = env
        .api(Method::POST, "/api/v1/auth/login", None, login)
        .await;
    let bob_and: User = (
        bob_ios.0,
        id_of(&r["device_id"]),
        r["access_token"].as_str().unwrap().into(),
    );
    let dm_body = json!({"conv_type": "DIRECT", "member_user_ids": [bob_ios.0]});
    let dm_a = env
        .api(
            Method::POST,
            "/api/v1/conversations",
            Some(&alice.2),
            dm_body.clone(),
        )
        .await;
    let dm_c = env
        .api(
            Method::POST,
            "/api/v1/conversations",
            Some(&charlie.2),
            dm_body,
        )
        .await;
    (
        alice,
        bob_ios,
        bob_and,
        charlie,
        id_of(&dm_a["id"]),
        id_of(&dm_c["id"]),
    )
}

#[tokio::test]
async fn signaling_glare_busy_multidevice_timeout_and_block_push_live_pg() {
    let Some(env) = spawn_env().await else { return };
    let (alice, bob_ios, bob_and, charlie, alice_dm, charlie_dm) = setup_users_and_dms(&env).await;
    let mut ws_a = env.connect_ws(&alice, proto::Platform::Linux).await;
    let mut ws_bi = env.connect_ws(&bob_ios, proto::Platform::Ios).await;
    if alice.0 < bob_ios.0 {
        verify_glare(&mut ws_a, &mut ws_bi, alice_dm).await;
    } else {
        verify_glare(&mut ws_bi, &mut ws_a, alice_dm).await;
    }
    let _ = env
        .api(
            Method::PUT,
            "/api/v1/devices/current/push-token",
            Some(&bob_ios.2),
            json!({"push_token": null, "voip_push_token": "voip_bob_ios"}),
        )
        .await;
    let _ = env
        .api(
            Method::PUT,
            "/api/v1/devices/current/push-token",
            Some(&bob_and.2),
            json!({"push_token": "fcm_bob_and", "voip_push_token": null}),
        )
        .await;
    let mut ws = [
        ws_a,
        ws_bi,
        env.connect_ws(&bob_and, proto::Platform::Android).await,
        env.connect_ws(&charlie, proto::Platform::Linux).await,
    ];
    verify_ring_and_busy(&env, alice_dm, charlie_dm, &mut ws).await;
    verify_answer_and_hangup(&env, bob_ios.1, &mut ws).await;
    verify_reject_excludes_actor(alice_dm, &mut ws).await;
    verify_timeout_45s(&env, alice_dm, &mut ws).await;
    verify_block_push(&env, &alice, &bob_ios, alice_dm, &mut ws).await;
    for conn in ws {
        conn.close().await;
    }
    env.mock_task.abort();
    let _ = env.running.shutdown("TEST_TEARDOWN").await;
}

async fn assert_no_replay_on_connect(env: &Env, user: &User, seq: u64, reason: &str) {
    let mut ws = env.connect_ws(user, proto::Platform::Android).await;
    ws.send(seq, Body::Ping(proto::Ping { seq })).await;
    ws.wait(|cid, b| {
        assert!(!matches!(b, Body::CallInvite(_)), "{reason}");
        cid == seq && matches!(b, Body::Pong(_))
    })
    .await;
    ws.close().await;
}

async fn verify_no_replay_after_reject(
    env: &Env,
    alice_dm: Uuid,
    bob_and: &User,
    ws_a: &mut WsConn,
    ws_bi: &mut WsConn,
) {
    let hup = proto::CallHangup {
        call_id: "c_wake_replay".into(),
        reason: "NORMAL".into(),
    };
    ws_a.send(54, Body::CallHangup(hup)).await;
    ws_bi.expect_call("hangup", "c_wake_replay", "").await;

    ws_a.send(55, invite("c_wake_rej", alice_dm)).await;
    ws_bi.expect_call("invite", "c_wake_rej", "").await;
    let rej = proto::CallReject {
        call_id: "c_wake_rej".into(),
        reason: "DECLINED".into(),
    };
    ws_bi.send(56, Body::CallReject(rej)).await;
    ws_a.wait(|_, b| matches!(b, Body::CallReject(r) if r.call_id == "c_wake_rej"))
        .await;
    assert_no_replay_on_connect(env, bob_and, 57, "must not replay after CallReject").await;
}

#[tokio::test]
async fn offline_callee_receives_replayed_call_invite_on_ws_connect_live_pg() {
    let Some(env) = spawn_env().await else { return };
    let (alice, bob_ios, bob_and, _charlie, alice_dm, _charlie_dm) =
        setup_users_and_dms(&env).await;
    let mut ws_a = env.connect_ws(&alice, proto::Platform::Linux).await;

    // 1. Bob has 0 WS connections when Alice sends CallInvite with a specific sdp_offer.
    let offer_sdp = "v=0\r\no=- 9001 1 IN IP4 127.0.0.1\r\ns=offline-wake-offer";
    ws_a.send(
        50,
        Body::CallInvite(proto::CallInvite {
            call_id: "c_wake_replay".into(),
            conversation_id: alice_dm.to_string(),
            media_kind: proto::CallMediaKind::Video as i32,
            sdp_offer: offer_sdp.into(),
            ..proto::CallInvite::default()
        }),
    )
    .await;
    ws_a.send(51, Body::Ping(proto::Ping { seq: 51 })).await;
    ws_a.wait(|cid, b| cid == 51 && matches!(b, Body::Pong(_)))
        .await;

    // 2. Bob wakes up and connects /v1/ws -> automatically receives replayed CallInvite with exact sdp_offer.
    let mut ws_bi = env.connect_ws(&bob_ios, proto::Platform::Ios).await;
    ws_bi
        .wait(|_, b| {
            matches!(
                b,
                Body::CallInvite(inv)
                    if inv.call_id == "c_wake_replay"
                        && inv.caller_user_id == alice.0.to_string()
                        && inv.sdp_offer == offer_sdp
            )
        })
        .await;

    // 3. Bob answers successfully; subsequent sibling connect must NOT replay CallInvite.
    let ans = proto::CallAnswer {
        call_id: "c_wake_replay".into(),
        callee_device_id: String::new(),
        sdp_answer: "v=0\r\ns=wake-answer".into(),
    };
    ws_bi.send(52, Body::CallAnswer(ans)).await;
    ws_a.expect_call("answer", "c_wake_replay", "").await;
    assert_no_replay_on_connect(&env, &bob_and, 53, "must not replay after CallAnswer").await;

    verify_no_replay_after_reject(&env, alice_dm, &bob_and, &mut ws_a, &mut ws_bi).await;
    ws_a.close().await;
    ws_bi.close().await;
    env.mock_task.abort();
    let _ = env.running.shutdown("TEST_TEARDOWN").await;
}

//! Phase 2 independent `AppSec` & STRIDE abuse-case integration tests on live PG18 (`Wave 4A`):
//! BOLA/IDOR, bidirectional `user_blocks`, TURN SSRF, `401 SESSION_REVOKED`, self-report, Zero-PII.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::sync::{Arc, Mutex};
use std::{io, net::IpAddr};

use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tracing_subscriber::fmt::MakeWriter;
use uuid::Uuid;

use chat_common::security::Redacted;
use chat_gateway::app::{RunningGateway, run_migrations};
use chat_gateway::modules::calls::is_forbidden_turn_peer_ip;
use chat_gateway::push::{CallPushMediaKind, IncomingCallPushRequest};
use chat_gateway::state::{AppState, GatewayConfig};
use chat_proto::v1::{self as proto, wire_payload::Body};

use common::{database_url_from_env, require_live_services, ws_client::WsConn};

const TURN_SECRET: &str = "TURN_TOP_SECRET_KEY_PHASE2_APPSEC_9911";
const VOIP_SECRET: &str = "VOIP_PUSH_SECRET_TOKEN_APNS_7788";
const FCM_SECRET: &str = "FCM_PUSH_SECRET_TOKEN_ANDR_6655";
const SDP_OFFER_SEC: &str = "v=0\r\na=fingerprint:sha-256 SDP_OFF_SEC_AA11";
const SDP_ANS_SEC: &str = "v=0\r\na=fingerprint:sha-256 SDP_ANS_SEC_BB22";

type PushCapture = Arc<Mutex<Vec<Value>>>;
type User = (Uuid, Uuid, String, String);

#[derive(Clone, Default)]
struct LogBuf(Arc<Mutex<Vec<u8>>>);

impl io::Write for LogBuf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogBuf {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

struct SecEnv {
    running: RunningGateway,
    http: Client,
    pushes: PushCapture,
    mock_task: tokio::task::JoinHandle<()>,
    _dir: TempDir,
}

async fn rec_push(State(log): State<PushCapture>, Json(body): Json<Value>) -> StatusCode {
    log.lock().unwrap().push(body);
    StatusCode::OK
}

async fn spawn_env() -> Option<SecEnv> {
    let Some(db_url) = database_url_from_env() else {
        assert!(!require_live_services(), "DATABASE_URL required");
        return None;
    };
    let Ok(pool) = sqlx::PgPool::connect(&db_url).await else {
        assert!(!require_live_services(), "PG18 unreachable");
        return None;
    };
    run_migrations(&pool).await.unwrap();
    let pushes: PushCapture = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/3/device/{tok}", post(rec_push))
        .route("/fcm/send", post(rec_push))
        .with_state(Arc::clone(&pushes));
    let push_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let met_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (push_addr, http_addr) = (push_l.local_addr().unwrap(), http_l.local_addr().unwrap());
    let mock_task = tokio::spawn(async move {
        let _ = axum::serve(push_l, app).await;
    });
    let dir = TempDir::new().unwrap();
    let mut cfg = GatewayConfig::for_testing(db_url, dir.path().to_path_buf());
    cfg.public_base_url = format!("http://{http_addr}");
    cfg.turn.shared_secret = Some(Redacted::new(TURN_SECRET.to_owned()));
    cfg.push.apns_push_endpoint = Some(format!("http://{push_addr}"));
    cfg.push.apns_voip_topic = Some("com.chat.app.voip".to_owned());
    cfg.push.fcm_push_endpoint = Some(format!("http://{push_addr}/fcm/send"));
    let state = AppState::build(pool, &cfg).await.unwrap();
    let _ = state.ttl_gc.run_cycle().await;
    let running = RunningGateway::start(state, &cfg, http_l, met_l, false, false)
        .await
        .unwrap();
    let http = Client::builder().no_proxy().build().unwrap();
    Some(SecEnv {
        running,
        http,
        pushes,
        mock_task,
        _dir: dir,
    })
}

impl SecEnv {
    async fn call(&self, m: Method, p: &str, tok: &str, b: Option<Value>) -> (u16, String, Value) {
        let mut r = self
            .http
            .request(m, format!("http://{}{p}", self.running.http_addr));
        if !tok.is_empty() {
            r = r.header("authorization", format!("Bearer {tok}"));
        }
        if let Some(body) = b {
            r = r.json(&body);
        }
        let resp = r.send().await.unwrap();
        let code = resp.status().as_u16();
        let raw = resp.text().await.unwrap();
        let val = serde_json::from_str(&raw).unwrap_or(Value::Null);
        (code, raw, val)
    }

    async fn reg(&self, pfx: &str, plat: &str) -> User {
        let s = &Uuid::now_v7().simple().to_string()[20..];
        let (u, pw) = (format!("{pfx}_{s}"), format!("ApP$ec!_{s}"));
        let body = json!({
            "username": u, "email": format!("{u}@sec.test"), "password": pw, "display_name": pfx,
            "device_name": plat, "platform": plat, "app_version": "0.2.0", "invite_code": null
        });
        let (st, _, v) = self
            .call(Method::POST, "/api/v1/auth/register", "", Some(body))
            .await;
        assert_eq!(st, 201);
        let uid = Uuid::parse_str(v["user"]["id"].as_str().unwrap()).unwrap();
        let did = Uuid::parse_str(v["device_id"].as_str().unwrap()).unwrap();
        (uid, did, v["access_token"].as_str().unwrap().to_owned(), pw)
    }

    async fn dm(&self, u: &User, peer: Uuid) -> Uuid {
        let body = Some(json!({ "conv_type": "DIRECT", "member_user_ids": [peer] }));
        let (st, _, v) = self
            .call(Method::POST, "/api/v1/conversations", &u.2, body)
            .await;
        assert!(st == 200 || st == 201);
        Uuid::parse_str(v["id"].as_str().unwrap()).unwrap()
    }

    async fn ws(&self, u: &User) -> WsConn {
        let deps = Arc::clone(&self.running.state.ws_deps);
        WsConn::connect(deps, &u.2, u.1, proto::Platform::Linux).await
    }

    async fn stop(self) {
        self.mock_task.abort();
        let _ = self.running.shutdown("SEC_TEARDOWN").await;
    }
}

async fn expect_ws_err(ws: &mut WsConn, cid: u64, body: Body, code: proto::ErrorCode) -> String {
    ws.send(cid, body).await;
    let mut msg = String::new();
    ws.wait(|got_cid, got| {
        if got_cid == cid
            && let Body::ErrorFrame(ef) = got
        {
            assert_eq!(ef.code, code as i32, "unexpected ErrorFrame: {ef:?}");
            msg.clone_from(&ef.message);
            return true;
        }
        false
    })
    .await;
    msg
}

async fn assert_bola_rejected(ws_m: &mut WsConn, id: &str, base: u64) -> Vec<String> {
    let ans = proto::CallAnswer {
        call_id: id.into(),
        callee_device_id: String::new(),
        sdp_answer: SDP_ANS_SEC.into(),
    };
    let ice = proto::CallIceCandidate {
        call_id: id.into(),
        candidate: "candidate:1 1 UDP 2122252543 198.51.100.77 54400 typ host".into(),
        sdp_mid: "0".into(),
        sdp_mline_index: 0,
    };
    let frames = [
        Body::CallAnswer(ans),
        Body::CallHangup(proto::CallHangup {
            call_id: id.into(),
            reason: "HIJACK".into(),
        }),
        Body::CallIceCandidate(ice),
        Body::CallIceRestart(proto::CallIceRestart {
            call_id: id.into(),
            sdp_offer: SDP_OFFER_SEC.into(),
            is_answer: false,
        }),
    ];
    let mut out = Vec::with_capacity(frames.len());
    for (i, f) in frames.into_iter().enumerate() {
        let cid = base + u64::try_from(i).unwrap();
        out.push(expect_ws_err(ws_m, cid, f, proto::ErrorCode::Forbidden).await);
    }
    out
}

fn call_inv(call_id: &str, conv: &str) -> Body {
    Body::CallInvite(proto::CallInvite {
        call_id: call_id.into(),
        conversation_id: conv.into(),
        media_kind: proto::CallMediaKind::Video as i32,
        sdp_offer: SDP_OFFER_SEC.into(),
        ..proto::CallInvite::default()
    })
}

#[tokio::test]
async fn bola_third_party_cannot_answer_hangup_or_inject_ice_into_1to1_call_live_pg() {
    let Some(env) = spawn_env().await else { return };
    let (a, b) = (env.reg("ba", "LINUX").await, env.reg("bb", "LINUX").await);
    let m = env.reg("bm", "LINUX").await;
    let dm = env.dm(&a, b.0).await;
    let (mut ws_a, mut ws_b) = (env.ws(&a).await, env.ws(&b).await);
    let mut ws_m = env.ws(&m).await;

    ws_a.send(10, call_inv("c_bola", &dm.to_string())).await;
    ws_b.expect_call("invite", "c_bola", "").await;
    let errs1 = assert_bola_rejected(&mut ws_m, "c_bola", 100).await;
    assert_eq!(env.running.state.call_signaling.active_call_count(), 1);

    let ans = proto::CallAnswer {
        call_id: "c_bola".into(),
        callee_device_id: String::new(),
        sdp_answer: SDP_ANS_SEC.into(),
    };
    ws_b.send(20, Body::CallAnswer(ans)).await;
    ws_a.expect_call("answer", "c_bola", "").await;
    let errs2 = assert_bola_rejected(&mut ws_m, "c_bola", 200).await;
    assert_eq!(env.running.state.call_signaling.active_call_count(), 1);
    for msg in errs1.iter().chain(&errs2) {
        assert!(!msg.contains("SDP_OFF_SEC_AA11") && !msg.contains("SDP_ANS_SEC_BB22"));
    }

    let hup = proto::CallHangup {
        call_id: "c_bola".into(),
        reason: "OK".into(),
    };
    ws_a.send(30, Body::CallHangup(hup)).await;
    ws_b.expect_call("hangup", "c_bola", "").await;
    assert_eq!(env.running.state.call_signaling.active_call_count(), 0);
    for c in [ws_a, ws_b, ws_m] {
        c.close().await;
    }
    env.stop().await;
}

async fn assert_both_ways_blocked(
    env: &SecEnv,
    users: (&User, &User),
    ws: (&mut WsConn, &mut WsConn),
    dm: Uuid,
    tag: &str,
) {
    env.pushes.lock().unwrap().clear();
    let (dm_s, forb) = (dm.to_string(), proto::ErrorCode::Forbidden);
    let _ = expect_ws_err(ws.0, 50, call_inv(&format!("{tag}_a2b"), &dm_s), forb).await;
    let _ = expect_ws_err(ws.1, 51, call_inv(&format!("{tag}_b2a"), &dm_s), forb).await;
    for (caller, callee) in [(users.0.0, users.1.0), (users.1.0, users.0.0)] {
        let req = IncomingCallPushRequest {
            call_id: format!("{tag}_p"),
            conversation_id: dm,
            caller_user_id: caller,
            caller_display_name: "Caller".into(),
            recipient_user_id: callee,
            media_kind: CallPushMediaKind::Audio,
            created_at_ms: 1_700_000_000_000,
        };
        let rep = env.running.state.push.dispatch_incoming_call(&req).await;
        assert!(rep.blocked_by_user_block && rep.attempted == 0 && rep.delivered == 0);
    }
    assert!(env.pushes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn bidirectional_user_blocks_prevent_call_invite_and_push_both_ways_live_pg() {
    let Some(env) = spawn_env().await else { return };
    let (a, b) = (env.reg("ka", "IOS").await, env.reg("kb", "ANDROID").await);
    let p_tok = "/api/v1/devices/current/push-token";
    let tok_a = Some(json!({ "push_token": null, "voip_push_token": VOIP_SECRET }));
    let tok_b = Some(json!({ "push_token": FCM_SECRET, "voip_push_token": null }));
    let _ = env.call(Method::PUT, p_tok, &a.2, tok_a).await;
    let _ = env.call(Method::PUT, p_tok, &b.2, tok_b).await;
    let dm = env.dm(&a, b.0).await;
    let (mut ws_a, mut ws_b) = (env.ws(&a).await, env.ws(&b).await);
    let p_blk = "/api/v1/users/blocks";
    let blk_a = Some(json!({ "blocked_user_id": a.0 }));
    assert!(env.call(Method::POST, p_blk, &b.2, blk_a).await.0 < 300);
    assert_both_ways_blocked(&env, (&a, &b), (&mut ws_a, &mut ws_b), dm, "b_blk_a").await;
    let del_a = format!("{p_blk}/{}", a.0);
    assert_eq!(env.call(Method::DELETE, &del_a, &b.2, None).await.0, 204);
    let blk_b = Some(json!({ "blocked_user_id": b.0 }));
    assert!(env.call(Method::POST, p_blk, &a.2, blk_b).await.0 < 300);
    assert_both_ways_blocked(&env, (&a, &b), (&mut ws_a, &mut ws_b), dm, "a_blk_b").await;
    ws_a.close().await;
    ws_b.close().await;
    env.stop().await;
}

#[test]
fn turn_ssrf_guard_rejects_ipv4_mapped_cgnat_multicast_ula_link_local_and_loopback() {
    let denied = "0.0.0.0 127.0.0.1 127.255.255.254 10.0.0.1 172.16.0.1 172.31.255.254 \
        192.168.0.1 100.64.0.0 100.64.0.1 100.127.255.255 169.254.169.254 224.0.0.1 \
        239.255.255.250 255.255.255.255 :: ::1 fe80::1 febf::1 fc00::1 fd00::1 ff02::1 \
        ::ffff:127.0.0.1 ::ffff:169.254.169.254 ::ffff:10.0.0.1 ::ffff:100.64.0.1 ::ffff:192.168.1.1";
    for s in denied.split_whitespace() {
        let ip: IpAddr = s.parse().unwrap();
        assert!(is_forbidden_turn_peer_ip(ip));
    }
    let allowed = "1.1.1.1 8.8.8.8 100.63.255.255 100.128.0.0 172.15.255.255 172.32.0.1 \
        ::ffff:8.8.8.8 2606:4700:4700::1111";
    for s in allowed.split_whitespace() {
        let ip: IpAddr = s.parse().unwrap();
        assert!(!is_forbidden_turn_peer_ip(ip));
    }
}

#[tokio::test]
async fn revoked_session_self_report_and_zero_pii_error_and_log_hygiene_live_pg() {
    let log_buf = LogBuf::default();
    let sub = tracing_subscriber::fmt()
        .json()
        .with_writer(log_buf.clone())
        .finish();
    let dispatch = tracing::Dispatch::new(sub);
    let Some(env) = spawn_env().await else { return };
    let (a, b) = {
        let _g = tracing::dispatcher::set_default(&dispatch);
        (env.reg("pa", "IOS").await, env.reg("pb", "LINUX").await)
    };
    let p_tok = "/api/v1/devices/current/push-token";
    let p_body = Some(json!({ "push_token": FCM_SECRET, "voip_push_token": VOIP_SECRET }));
    let (_, tok_raw, _) = env.call(Method::PUT, p_tok, &a.2, p_body).await;
    let s_rep = Some(json!({ "target_user_id": a.0, "reason_code": "SPAM" }));
    let (sr_st, sr_raw, sr_v) = env.call(Method::POST, "/api/v1/reports", &a.2, s_rep).await;
    assert_eq!((sr_st, &sr_v["error_code"]), (400, &json!("INVALID_INPUT")));
    let sql = "SELECT COUNT(*) FROM abuse_reports WHERE reporter_id = $1";
    let pool = &env.running.state.pool;
    let (cnt,): (i64,) = sqlx::query_as(sql).bind(a.0).fetch_one(pool).await.unwrap();
    assert_eq!(cnt, 0);
    let mut ws_a = env.ws(&a).await;
    let bad = call_inv("bad_id", "not-a-uuid");
    let ws_err = {
        let _g = tracing::dispatcher::set_default(&dispatch);
        expect_ws_err(&mut ws_a, 77, bad, proto::ErrorCode::InvalidInput).await
    };
    ws_a.close().await;
    let out = env
        .call(Method::POST, "/api/v1/auth/logout", &a.2, Some(json!({})))
        .await;
    assert_eq!(out.0, 204);
    let p_ice = "/api/v1/calls/ice-servers";
    let (ice_st, ice_raw, ice_v) = env.call(Method::GET, p_ice, &a.2, None).await;
    let rep_b = Some(json!({ "target_user_id": b.0, "reason_code": "HARASSMENT" }));
    let (rep_st, rep_raw, rep_v) = env.call(Method::POST, "/api/v1/reports", &a.2, rep_b).await;
    assert_eq!((ice_st, rep_st), (401, 401));
    assert_eq!(ice_v["error_code"], json!("SESSION_REVOKED"));
    assert_eq!(rep_v["error_code"], json!("SESSION_REVOKED"));
    let logs = String::from_utf8(log_buf.0.lock().unwrap().clone()).unwrap();
    let all = format!("{tok_raw}\n{sr_raw}\n{ws_err}\n{ice_raw}\n{rep_raw}\n{logs}");
    for s in [TURN_SECRET, VOIP_SECRET, FCM_SECRET] {
        assert!(!all.contains(s), "Zero-PII leak detected");
    }
    for s in ["SDP_OFF_SEC_AA11", &a.3, &a.2] {
        assert!(!all.contains(s), "Zero-PII leak detected");
    }
    env.stop().await;
}

//! Phase 3 independent `AppSec` & STRIDE abuse-case integration tests on live PG18 (`WP-29`):
//! SFU `CallJoinToken` forgery/expiry/`HS256`/wrong-room/peer-mismatch, SFU & MBB BOLA/IDOR,
//! mid-call kick `< 3s` reconnect block, `SEC-G2-M01` (`64 KiB` JSON `DoS`), `SEC-G2-M02` (`403`
//! non-member & cross-conversation report spoofing), and Zero-PII log/error hygiene.

mod common;

use std::io;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::Method;
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tracing_subscriber::fmt::MakeWriter;
use uuid::Uuid;

use chat_common::clock::Clock as _;
use chat_common::security::CallJoinTokenClaims;
use chat_gateway::modules::calls::{DEFAULT_SFU_TOKEN_AUDIENCE, DEFAULT_SFU_TOKEN_ISSUER};
use chat_proto::v1::{self as proto, wire_payload::Body};

use common::sfu_live_fixtures::{SfuLiveEnv, Usr, ans, ctrl, sfu_body};
use common::ws_client::WsConn;

const SDP_SECRET_MARKER: &str = "v=0\r\na=fingerprint:sha-256 P3_SDP_SECRET_9988";

#[derive(Clone, Default)]
struct JsonLogSink(Arc<Mutex<Vec<u8>>>);

impl io::Write for JsonLogSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Ok(mut guard) = self.0.lock() {
            guard.extend_from_slice(buf);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for JsonLogSink {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

fn global_log_sink() -> &'static JsonLogSink {
    static SINK: OnceLock<JsonLogSink> = OnceLock::new();
    SINK.get_or_init(|| {
        let sink = JsonLogSink::default();
        let sub = tracing_subscriber::fmt()
            .json()
            .with_writer(sink.clone())
            .finish();
        let _ = tracing::subscriber::set_global_default(sub);
        sink
    })
}

async fn ws_err(ws: &mut WsConn, corr: u64, body: Body, code: proto::ErrorCode) -> String {
    ws.send(corr, body).await;
    let mut err_msg = String::new();
    ws.wait(|got_corr, got_body| {
        if got_corr == corr
            && let Body::ErrorFrame(frame) = got_body
        {
            assert_eq!(frame.code, code as i32, "unexpected ErrorFrame: {frame:?}");
            err_msg.clone_from(&frame.message);
            return true;
        }
        false
    })
    .await;
    err_msg
}

async fn join_sfu(ws: &mut WsConn, corr: u64, rm: &str, jwt: &str) {
    ctrl(ws, corr, rm, "JOIN", json!({ "call_join_token": jwt })).await;
}

async fn finish(env: SfuLiveEnv, wss: Vec<WsConn>, convs: &[Uuid], uids: &[Uuid]) {
    for sql in [
        "DELETE FROM abuse_reports WHERE reporter_id = ANY($1) OR target_user_id = ANY($1)",
        "DELETE FROM user_blocks WHERE blocker_id = ANY($1) OR blocked_id = ANY($1)",
        "DELETE FROM audit_logs WHERE actor_user_id = ANY($1)",
    ] {
        let _ = sqlx::query(sql).bind(uids).execute(&env.pool).await;
    }
    env.done(wss, convs, uids).await;
}

fn ed_key(seed: u8) -> EncodingKey {
    let mut pkcs8 = [0_u8; 48];
    pkcs8[..16]
        .copy_from_slice(b"\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20");
    pkcs8[16..].copy_from_slice(&[seed; 32]);
    EncodingKey::from_ed_der(&pkcs8)
}

fn build_abused_tokens(room_id: &str, usr: &Usr, now: i64) -> [String; 3] {
    let c300 = CallJoinTokenClaims {
        room_id: room_id.to_owned(),
        sub: usr.0,
        did: usr.1,
        can_publish: true,
        can_screen_share: true,
        iat: now,
        exp: now + 300,
        iss: DEFAULT_SFU_TOKEN_ISSUER.to_owned(),
        aud: DEFAULT_SFU_TOKEN_AUDIENCE.to_owned(),
    };
    let ed_hdr = Header::new(Algorithm::EdDSA);
    let forged = jsonwebtoken::encode(&ed_hdr, &c300, &ed_key(0xA5)).unwrap_or_default();
    let hs_key = EncodingKey::from_secret(&[0x37_u8; 32]);
    let hs256 =
        jsonwebtoken::encode(&Header::new(Algorithm::HS256), &c300, &hs_key).unwrap_or_default();
    let c600 = CallJoinTokenClaims {
        exp: now + 600,
        ..c300
    };
    let over_ttl = jsonwebtoken::encode(&ed_hdr, &c600, &ed_key(0x37)).unwrap_or_default();
    [forged, hs256, over_ttl]
}

async fn raw_http(base_url: &str, req_line: &str, tok: &str, tail: &str) -> io::Result<String> {
    let host = base_url.trim_start_matches("http://");
    let raw = format!(
        "{req_line} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {tok}\r\nConnection: close\r\n{tail}"
    );
    let mut tcp = TcpStream::connect(host).await?;
    tcp.write_all(raw.as_bytes()).await?;
    let mut resp = String::new();
    let _ = tcp.read_to_string(&mut resp).await;
    Ok(resp)
}

#[tokio::test]
async fn sfu_join_rejects_forged_expired_hs256_wrong_room_and_peer_mismatch_tokens_live_pg() {
    // Arrange
    let Some(env) = SfuLiveEnv::spawn(4).await else {
        return;
    };
    let users = env.seed(2).await;
    let (alice, bob) = (&users[0], &users[1]);
    let conv_a = env.conv(alice, "GROUP", &[bob.0]).await;
    let conv_b = env.conv(alice, "GROUP", &[bob.0]).await;
    let (st_a, tok_a) = env.tok("call-tok-a", conv_a, alice, 300).await;
    let (st_b, tok_b) = env.tok("call-tok-b", conv_b, alice, 300).await;
    assert_eq!((st_a, st_b), (200, 200));
    let rm_a = tok_a["room_id"].as_str().expect("rm_a");
    let rm_b = tok_b["room_id"].as_str().expect("rm_b");
    let jwt_a = tok_a["call_join_token"].as_str().expect("jwt_a");
    let bad_tokens = build_abused_tokens(rm_a, alice, env.clk.now_unix_secs());
    let (mut ws_a, mut ws_b) = (env.ws(alice).await, env.ws(bob).await);

    // Act & Assert: forged Ed25519, HS256 alg-confusion, TTL > 300s, and wrong-room replay
    for (idx, bad) in bad_tokens.iter().enumerate() {
        assert!(!bad.is_empty());
        let corr = 10 + u64::try_from(idx).expect("corr");
        let join = sfu_body(rm_a, "JOIN", &json!({ "call_join_token": bad }));
        ws_err(&mut ws_a, corr, join, proto::ErrorCode::Unauthenticated).await;
    }
    let wrong_room = sfu_body(rm_b, "JOIN", &json!({ "call_join_token": jwt_a }));
    ws_err(&mut ws_a, 20, wrong_room, proto::ErrorCode::Unauthenticated).await;

    // Act & Assert: peer mismatch (Bob replaying Alice's valid token) & expired token (> 300s)
    let stolen_peer = sfu_body(rm_a, "JOIN", &json!({ "call_join_token": jwt_a }));
    ws_err(&mut ws_b, 21, stolen_peer, proto::ErrorCode::Forbidden).await;
    env.clk.advance_secs(301);
    let expired = sfu_body(rm_a, "JOIN", &json!({ "call_join_token": jwt_a }));
    ws_err(&mut ws_a, 22, expired, proto::ErrorCode::Unauthenticated).await;

    finish(env, vec![ws_a, ws_b], &[conv_a, conv_b], &[alice.0, bob.0]).await;
}

#[tokio::test]
async fn sfu_bola_blocks_outsider_token_control_and_third_party_invite_abuse_live_pg() {
    // Arrange
    let Some(env) = SfuLiveEnv::spawn(4).await else {
        return;
    };
    let users = env.seed(4).await;
    let (alice, bob, mallory, dave) = (&users[0], &users[1], &users[2], &users[3]);
    let grp = env.conv(alice, "GROUP", &[bob.0]).await;
    let dm = env.conv(alice, "DIRECT", &[bob.0]).await;
    let (st_ok, tj) = env.tok("bola-grp", grp, alice, 180).await;
    assert_eq!(st_ok, 200);
    let rm = tj["room_id"].as_str().expect("room_id");
    let jwt_a = tj["call_join_token"].as_str().expect("jwt");
    let (mut ws_a, mut ws_b) = (env.ws(alice).await, env.ws(bob).await);
    let mut ws_m = env.ws(mallory).await;
    join_sfu(&mut ws_a, 1, rm, jwt_a).await;

    // Act & Assert 1: outsider denied /sfu-token (403), unjoined controls & forged server frame
    let (st_m, err_m) = env.tok("bola-grp", grp, mallory, 180).await;
    assert_eq!((st_m, &err_m["error_code"]), (403, &json!("FORBIDDEN")));
    let acts = ["CREATE_TRANSPORT", "PRODUCE", "CONSUME", "LEAVE"];
    for (idx, act) in acts.iter().enumerate() {
        let corr = 30 + u64::try_from(idx).expect("corr");
        let req = sfu_body(rm, act, &json!({}));
        ws_err(&mut ws_m, corr, req, proto::ErrorCode::Forbidden).await;
    }
    let forged_srv = Body::ReconnectMedia(proto::ReconnectMedia {
        room_id: rm.to_owned(),
        jitter_ms: 100,
        reason: "FORGED".to_owned(),
    });
    ws_err(&mut ws_m, 39, forged_srv, proto::ErrorCode::InvalidInput).await;

    // Act & Assert 2: outsider & user_blocks blocked from Make-Before-Break CallInviteThirdParty
    let inv = proto::CallInvite {
        call_id: "p2p-sec".to_owned(),
        conversation_id: dm.to_string(),
        media_kind: proto::CallMediaKind::Video as i32,
        sdp_offer: SDP_SECRET_MARKER.to_owned(),
        ..proto::CallInvite::default()
    };
    ws_a.send(40, Body::CallInvite(inv)).await;
    ws_b.expect_call("invite", "p2p-sec", "").await;
    ans(&mut ws_b, 41, "p2p-sec", bob.1).await;
    ws_a.expect_call("answer", "p2p-sec", "").await;

    let inv_dave = || {
        Body::CallInviteThirdParty(proto::CallInviteThirdParty {
            call_id: "p2p-sec".to_owned(),
            invite_user_ids: vec![dave.0.to_string()],
        })
    };
    ws_err(&mut ws_m, 42, inv_dave(), proto::ErrorCode::Forbidden).await;
    let blk = json!({ "blocked_user_id": alice.0 });
    assert_eq!(env.post("/api/v1/users/blocks", dave, blk).await.0, 201);
    ws_err(&mut ws_a, 43, inv_dave(), proto::ErrorCode::Forbidden).await;

    let uids = [alice.0, bob.0, mallory.0, dave.0];
    finish(env, vec![ws_a, ws_b, ws_m], &[grp, dm], &uids).await;
}

#[tokio::test]
async fn sfu_mid_call_kick_evicts_under_3s_blocks_reconnect_and_preserves_zero_pii_live_pg() {
    // Arrange
    let sink = global_log_sink();
    let Some(env) = SfuLiveEnv::spawn(4).await else {
        return;
    };
    let users = env.seed(3).await;
    let (alice, bob, carol) = (&users[0], &users[1], &users[2]);
    let grp = env.conv(alice, "GROUP", &[bob.0, carol.0]).await;
    let (_, ta) = env.tok("kick-sec", grp, alice, 300).await;
    let (_, tb) = env.tok("kick-sec", grp, bob, 300).await;
    let rm = ta["room_id"].as_str().expect("rm");
    let alice_jwt = ta["call_join_token"].as_str().expect("jwt_a");
    let bob_jwt = tb["call_join_token"].as_str().expect("jwt_b");
    let (mut ws_a, mut ws_b) = (env.ws(alice).await, env.ws(bob).await);
    join_sfu(&mut ws_a, 1, rm, alice_jwt).await;
    join_sfu(&mut ws_b, 2, rm, bob_jwt).await;
    ws_a.wait(|_, b| matches!(b, Body::SfuEvent(e) if e.event_type == "PEER_JOINED"))
        .await;

    // Act: remove Bob mid-call (< 3s) and revoke Carol's session via logout
    let t0 = Instant::now();
    let del_url = format!("{}/api/v1/conversations/{grp}/members/{}", env.url, bob.0);
    let (del_st, _) = env.req(Method::DELETE, &del_url, &alice.2, None).await;
    assert_eq!(del_st, 204);
    assert!(t0.elapsed() < Duration::from_secs(3));
    ws_a.wait(|_, b| matches!(b, Body::SfuEvent(e) if e.event_type == "PEER_KICKED"))
        .await;

    // Assert: kicked Bob blocked on WS JOIN/CREATE_TRANSPORT & HTTP /sfu-token; revoked Carol 401
    let rejoin = sfu_body(rm, "JOIN", &json!({ "call_join_token": bob_jwt }));
    let err_txt = ws_err(&mut ws_b, 50, rejoin, proto::ErrorCode::Forbidden).await;
    let tr = sfu_body(rm, "CREATE_TRANSPORT", &json!({}));
    ws_err(&mut ws_b, 51, tr, proto::ErrorCode::Forbidden).await;
    assert_eq!(env.tok("kick-sec", grp, bob, 120).await.0, 403);

    let out_url = format!("{}/api/v1/auth/logout", env.url);
    let empty = Some(json!({}));
    let (out_st, _) = env.req(Method::POST, &out_url, &carol.2, empty).await;
    assert_eq!(out_st, 204);
    let (rev_st, rev_j) = env.tok("kick-sec", grp, carol, 120).await;
    assert_eq!(rev_st, 401);
    assert_eq!(rev_j["error_code"], "SESSION_REVOKED");

    let logs = String::from_utf8(sink.0.lock().expect("log lock").clone()).expect("utf8");
    for secret in [bob_jwt, &alice.2, &bob.2, &carol.2, SDP_SECRET_MARKER] {
        assert!(!logs.contains(secret) && !err_txt.contains(secret));
    }
    finish(env, vec![ws_a, ws_b], &[grp], &[alice.0, bob.0, carol.0]).await;
}

#[tokio::test]
async fn sec_g2_m01_and_m02_reject_oversized_sfu_json_and_cross_conv_report_spoofing_live_pg() {
    // Arrange
    let Some(env) = SfuLiveEnv::spawn(2).await else {
        return;
    };
    let users = env.seed(3).await;
    let (alice, bob, mallory) = (&users[0], &users[1], &users[2]);
    let conv_ab = env.conv(alice, "GROUP", &[bob.0]).await;
    let conv_m = env.conv(mallory, "GROUP", &[]).await;
    let pad_70k = "X".repeat(70 * 1024);

    // Act & Assert 1 (SEC-G2-M01): > 64 KiB on /sfu-token, chunked /reports & method-confused upload
    let sfu_bytes = serde_json::to_vec(&json!({ "room_id": pad_70k })).expect("json");
    let len_hdr = format!(
        "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        sfu_bytes.len()
    );
    let sfu_ep = "POST /api/v1/calls/c1/sfu-token";
    let r1 = raw_http(&env.url, sfu_ep, &alice.2, &len_hdr).await;
    assert!(r1.is_ok_and(|s| s.starts_with("HTTP/1.1 413 ")));

    let chunk = format!("{{\"reason_code\":\"SPAM\",\"details\":\"{pad_70k}\"}}");
    let chunk_payload = format!(
        "Content-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:X}\r\n{chunk}\r\n0\r\n\r\n",
        chunk.len()
    );
    let r2 = raw_http(&env.url, "POST /api/v1/reports", &alice.2, &chunk_payload).await;
    assert!(r2.is_ok_and(|s| s.starts_with("HTTP/1.1 413 ")));

    let up_req = format!("POST /api/v1/media/{}/upload-stream", Uuid::now_v7());
    let r3 = raw_http(&env.url, &up_req, &alice.2, "Content-Length: 71680\r\n\r\n").await;
    assert!(r3.is_ok_and(|s| s.starts_with("HTTP/1.1 413 ")));

    // Act & Assert 2 (SEC-G2-M02): non-member & cross-conversation report spoofing rejected 403
    let non_mem = json!({ "conversation_id": conv_ab, "reason_code": "SPAM" });
    assert_eq!(env.post("/api/v1/reports", mallory, non_mem).await.0, 403);
    let mut ws_a = env.ws(alice).await;
    let cmid = Uuid::now_v7().to_string();
    let msg = proto::SendMessageRequest {
        conversation_id: conv_ab.to_string(),
        client_msg_id: cmid.clone(),
        msg_type: proto::MessageType::Text as i32,
        body_text: "private".to_owned(),
        ..proto::SendMessageRequest::default()
    };
    ws_a.send(1, Body::SendMessageRequest(msg)).await;
    let mut smid = String::new();
    ws_a.wait(|_, b| {
        if let Body::SendMessageAck(a) = b
            && a.client_msg_id == cmid
        {
            smid.clone_from(&a.server_msg_id);
            return true;
        }
        false
    })
    .await;
    let spoof = json!({ "conversation_id": conv_m, "message_id": smid, "reason_code": "SPAM" });
    assert_eq!(env.post("/api/v1/reports", mallory, spoof).await.0, 403);

    let uids = [alice.0, bob.0, mallory.0];
    finish(env, vec![ws_a], &[conv_ab, conv_m], &uids).await;
}

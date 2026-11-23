//! Phase 3 Round-2 `AppSec` re-audit integration tests on live PG18 + real UDP sockets (`WP-29`):
//! verifies closure of `SEC-G3-H01` (cross-conversation `room_id` BOLA, pre-squatting & post-reap
//! token replay), `SEC-G3-M01` (immediate SFU UDP media teardown on `SessionRevoked`), and
//! `SEC-G3-L02` (`16 KiB` `SfuControlRequest.json_params` cap).

mod common;

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use tokio::net::UdpSocket;
use uuid::Uuid;

use chat_proto::v1::{self as proto, wire_payload::Body};
use chat_sfu_node::router::RFC8285_ONE_BYTE_PROFILE;

use common::sfu_live_fixtures::{SfuLiveEnv, ctrl, sfu_body};
use common::ws_client::WsConn;

async fn ws_err(ws: &mut WsConn, corr: u64, body: Body, code: proto::ErrorCode) {
    ws.send(corr, body).await;
    ws.wait(|got_corr, got_body| {
        if got_corr == corr
            && let Body::ErrorFrame(frame) = got_body
        {
            assert_eq!(frame.code, code as i32, "unexpected ErrorFrame: {frame:?}");
            return true;
        }
        false
    })
    .await;
}

async fn join_sfu(ws: &mut WsConn, corr: u64, rm: &str, jwt: &str) {
    ctrl(ws, corr, rm, "JOIN", json!({ "call_join_token": jwt })).await;
}

async fn finish(env: SfuLiveEnv, wss: Vec<WsConn>, convs: &[Uuid], uids: &[Uuid]) {
    let sql = "DELETE FROM audit_logs WHERE actor_user_id = ANY($1)";
    let _ = sqlx::query(sql).bind(uids).execute(&env.pool).await;
    env.done(wss, convs, uids).await;
}

fn srtp_packet(ssrc: u32, seq: u16, tag: &[u8]) -> Vec<u8> {
    let mut out = vec![0x90, 0x60];
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&[0x00, 0x00, 0xBB, 0x80]);
    out.extend_from_slice(&ssrc.to_be_bytes());
    out.extend_from_slice(&RFC8285_ONE_BYTE_PROFILE.to_be_bytes());
    out.extend_from_slice(b"\x00\x02\x10\x90\x20\x22\x00\x00\x00\x00");
    out.extend_from_slice(tag);
    out
}

async fn recv_udp_within(sock: &UdpSocket, timeout_ms: u64) -> Option<Vec<u8>> {
    let mut buf = [0_u8; 256];
    let recv = tokio::time::timeout(Duration::from_millis(timeout_ms), sock.recv_from(&mut buf))
        .await
        .ok()?
        .ok()?;
    buf.get(..recv.0).map(<[u8]>::to_vec)
}

async fn bind_connected_udp(
    ws: &mut WsConn,
    corr: u64,
    rm: &str,
    dir: &str,
) -> io::Result<(String, SocketAddr, UdpSocket)> {
    let params = json!({ "direction": dir });
    let tr = ctrl(ws, corr, rm, "CREATE_TRANSPORT", params).await;
    let sock = UdpSocket::bind("127.0.0.1:0").await?;
    let local_port = sock.local_addr()?.port();
    let tid = tr
        .get("transport_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let conn = json!({
        "transport_id": tid,
        "remote_ip": "127.0.0.1",
        "remote_port": local_port,
    });
    ctrl(ws, corr + 1, rm, "CONNECT_TRANSPORT", conn).await;
    let ip = tr
        .get("local_ip")
        .and_then(Value::as_str)
        .unwrap_or("127.0.0.1");
    let port = tr.get("local_port").and_then(Value::as_u64).unwrap_or(0);
    let sfu_addr: SocketAddr = format!("{ip}:{port}")
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 0)));
    Ok((tid, sfu_addr, sock))
}

#[tokio::test]
async fn sec_g3_h01_blocks_cross_conversation_room_id_bola_and_presquatting_live_pg() {
    // Arrange
    let Some(env) = SfuLiveEnv::spawn(4).await else {
        return;
    };
    let users = env.seed(3).await;
    let (alice, bob, mallory) = (&users[0], &users[1], &users[2]);
    let conv_victim = env.conv(alice, "GROUP", &[bob.0]).await;
    let conv_evil = env.conv(mallory, "GROUP", &[]).await;

    let (st_v, tok_v) = env.tok("victim-call", conv_victim, alice, 300).await;
    assert_eq!(st_v, 200);
    let victim_rm = tok_v["room_id"].as_str().expect("victim_rm");

    // Act & Assert 1: Mallory passes her own conv_evil + victim's active room_id -> 403 FORBIDDEN
    let hijack_active = json!({
        "conversation_id": conv_evil,
        "room_id": victim_rm,
        "ttl_secs": 300
    });
    let (st1, err1) = env
        .post("/api/v1/calls/evil-1/sfu-token", mallory, hijack_active)
        .await;
    assert_eq!((st1, err1["error_code"].as_str()), (403, Some("FORBIDDEN")));

    // Act & Assert 2: Mallory tries to pre-squat a future room_id under victim's namespace -> 403
    let future_victim_rm = format!("sfu-{conv_victim}-planned");
    let presquat_victim = json!({
        "conversation_id": conv_evil,
        "room_id": future_victim_rm,
    });
    let (st2, err2) = env
        .post("/api/v1/calls/evil-2/sfu-token", mallory, presquat_victim)
        .await;
    assert_eq!((st2, err2["error_code"].as_str()), (403, Some("FORBIDDEN")));

    // Act & Assert 3: Mallory tries to pre-squat an MBB upgrade room namespace -> 403
    let presquat_mbb = json!({
        "conversation_id": conv_evil,
        "room_id": "sfu-up-hijack",
    });
    let (st3, err3) = env
        .post("/api/v1/calls/evil-3/sfu-token", mallory, presquat_mbb)
        .await;
    assert_eq!((st3, err3["error_code"].as_str()), (403, Some("FORBIDDEN")));

    // Assert 4: legitimate member Alice can still allocate future_victim_rm cleanly -> 200
    let legit_body = json!({
        "conversation_id": conv_victim,
        "room_id": future_victim_rm,
    });
    let (st_ok, _) = env
        .post("/api/v1/calls/legit-2/sfu-token", alice, legit_body)
        .await;
    assert_eq!(st_ok, 200);

    let uids = [alice.0, bob.0, mallory.0];
    finish(env, Vec::new(), &[conv_victim, conv_evil], &uids).await;
}

#[tokio::test]
async fn sec_g3_h01_blocks_post_reap_token_replay_across_room_reallocation_live_pg() {
    // Arrange
    let Some(env) = SfuLiveEnv::spawn(4).await else {
        return;
    };
    let users = env.seed(3).await;
    let (alice, bob, carol) = (&users[0], &users[1], &users[2]);
    let grp = env.conv(alice, "GROUP", &[bob.0, carol.0]).await;
    let (_, ta) = env.tok("reap-sec", grp, alice, 300).await;
    let (_, tb) = env.tok("reap-sec", grp, bob, 300).await;
    let rm = ta["room_id"].as_str().expect("rm").to_owned();
    let alice_jwt = ta["call_join_token"].as_str().expect("jwt_a");
    let bob_jwt = tb["call_join_token"].as_str().expect("jwt_b").to_owned();

    let (mut ws_a, mut ws_b) = (env.ws(alice).await, env.ws(bob).await);
    join_sfu(&mut ws_a, 1, &rm, alice_jwt).await;
    join_sfu(&mut ws_b, 2, &rm, &bob_jwt).await;
    ws_a.wait(|_, b| matches!(b, Body::SfuEvent(e) if e.event_type == "PEER_JOINED"))
        .await;

    // Act: kick Bob, Alice leaves room, advance 61s (> 60s reap, < 300s token TTL), reap & recreate
    let del_url = format!("{}/api/v1/conversations/{grp}/members/{}", env.url, bob.0);
    let (del_st, _) = env.req(Method::DELETE, &del_url, &alice.2, None).await;
    assert_eq!(del_st, 204);
    ws_a.wait(|_, b| matches!(b, Body::SfuEvent(e) if e.event_type == "PEER_KICKED"))
        .await;
    ctrl(&mut ws_a, 3, &rm, "LEAVE", json!({})).await;

    env.clk.advance_secs(61);
    let reaped = env
        .gw
        .state
        .call_signaling
        .reap_empty_sfu_rooms()
        .await
        .expect("reap");
    assert!(reaped.contains(&rm), "expected {rm} in {reaped:?}");

    let (st_re, _) = env.tok("reap-sec", grp, alice, 300).await;
    assert_eq!(st_re, 200);

    // Assert: kicked Bob's still-unexpired 5m token is rejected on recreated room (330s cache)
    let replay = sfu_body(&rm, "JOIN", &json!({ "call_join_token": &bob_jwt }));
    ws_err(&mut ws_b, 10, replay, proto::ErrorCode::Forbidden).await;

    finish(env, vec![ws_a, ws_b], &[grp], &[alice.0, bob.0, carol.0]).await;
}

#[tokio::test]
async fn sec_g3_m01_and_l02_evict_sfu_udp_media_on_logout_and_cap_control_json_live_pg() {
    // Arrange
    let Some(env) = SfuLiveEnv::spawn(4).await else {
        return;
    };
    let users = env.seed(2).await;
    let (alice, bob) = (&users[0], &users[1]);
    let grp = env.conv(alice, "GROUP", &[bob.0]).await;
    let (_, ta) = env.tok("m01-sec", grp, alice, 300).await;
    let (_, tb) = env.tok("m01-sec", grp, bob, 300).await;
    let rm = ta["room_id"].as_str().expect("rm");
    let (mut ws_a, mut ws_b) = (env.ws(alice).await, env.ws(bob).await);
    join_sfu(&mut ws_a, 1, rm, ta["call_join_token"].as_str().expect("a")).await;
    join_sfu(&mut ws_b, 2, rm, tb["call_join_token"].as_str().expect("b")).await;

    let (tb_send, bob_sfu_addr, bob_udp) = bind_connected_udp(&mut ws_b, 10, rm, "send")
        .await
        .expect("bob udp");
    let (ta_recv, _, alice_udp) = bind_connected_udp(&mut ws_a, 20, rm, "recv")
        .await
        .expect("alice udp");
    let ssrc = 0x5566_7788_u32;
    let prod_req = json!({ "transport_id": tb_send, "kind": "video", "ssrc": ssrc });
    let prod = ctrl(&mut ws_b, 12, rm, "PRODUCE", prod_req).await;
    let cons_req = json!({ "transport_id": ta_recv, "producer_id": prod["producer_id"] });
    let cons = ctrl(&mut ws_a, 22, rm, "CONSUME", cons_req).await;

    let pkt1 = srtp_packet(ssrc, 1, b"BEFORE_LOGOUT");
    bob_udp.send_to(&pkt1, bob_sfu_addr).await.expect("udp1");
    assert_eq!(recv_udp_within(&alice_udp, 300).await, Some(pkt1));

    // Act 1 (SEC-G3-M01): Bob logs out -> SessionRevoked tears down Bob's SFU UDP transport
    let out_url = format!("{}/api/v1/auth/logout", env.url);
    let empty = Some(json!({}));
    let (out_st, _) = env.req(Method::POST, &out_url, &bob.2, empty).await;
    assert_eq!(out_st, 204);
    ws_a.wait(|_, b| matches!(b, Body::SfuEvent(e) if e.event_type == "PEER_LEFT"))
        .await;

    let pkt2 = srtp_packet(ssrc, 2, b"AFTER_LOGOUT");
    let _ = bob_udp.send_to(&pkt2, bob_sfu_addr).await;
    assert_eq!(recv_udp_within(&alice_udp, 200).await, None);

    // Act 2 (SEC-G3-L02): > 16 KiB json_params on SfuControlRequest rejected InvalidInput
    let big_params = serde_json::to_vec(&json!({
        "consumer_id": cons["consumer_id"],
        "pad": "Z".repeat(17 * 1024),
    }))
    .expect("big json");
    let oversized_ctrl = Body::SfuControlRequest(proto::SfuControlRequest {
        room_id: rm.to_owned(),
        action: "SET_LAYERS".to_owned(),
        call_join_token: String::new(),
        json_params: big_params,
    });
    let invalid = proto::ErrorCode::InvalidInput;
    ws_err(&mut ws_a, 30, oversized_ctrl, invalid).await;

    finish(env, vec![ws_a, ws_b], &[grp], &[alice.0, bob.0]).await;
}

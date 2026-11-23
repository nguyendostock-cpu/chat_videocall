//! Live PG18 integration test for offline callee `CallInvite` replay on WebSocket reconnect (`WP-19a`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use uuid::Uuid;

use chat_proto::v1::{self as proto, wire_payload::Body};

use common::push_signaling_fixtures::{
    PushSignalingEnv, User, call_invite_body, setup_users_and_dms, spawn_push_signaling_env,
};
use common::ws_client::WsConn;

#[tokio::test]
async fn offline_callee_receives_replayed_call_invite_on_ws_connect_live_pg() {
    // Arrange
    let Some(env) = spawn_push_signaling_env().await else {
        return;
    };
    let (alice, bob_ios, bob_and, _charlie, alice_dm, _charlie_dm) =
        setup_users_and_dms(&env).await;
    let mut ws_a = env.connect_ws(&alice, proto::Platform::Linux).await;

    // Act 1: Bob has 0 WS connections when Alice sends CallInvite with a specific sdp_offer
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

    // Act & Assert 2: Bob wakes up and connects /v1/ws -> receives replayed CallInvite with exact SDP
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

    // Act & Assert 3: After CallAnswer and CallReject, subsequent connects MUST NOT replay CallInvite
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
    env.teardown().await;
}

async fn assert_no_replay_on_connect(env: &PushSignalingEnv, user: &User, seq: u64, reason: &str) {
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
    env: &PushSignalingEnv,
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

    ws_a.send(55, call_invite_body("c_wake_rej", alice_dm))
        .await;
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

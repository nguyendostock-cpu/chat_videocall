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

use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

use chat_common::clock::Clock as _;
use chat_gateway::push::{CallPushMediaKind, IncomingCallPushRequest};
use chat_proto::v1::{self as proto, wire_payload::Body};

use common::push_signaling_fixtures::{
    PushSignalingEnv, User, call_invite_body, setup_users_and_dms, spawn_push_signaling_env,
    wait_pushes,
};
use common::ws_client::WsConn;

#[tokio::test]
async fn signaling_glare_busy_multidevice_timeout_and_block_push_live_pg() {
    // Arrange
    let Some(env) = spawn_push_signaling_env().await else {
        return;
    };
    let (alice, bob_ios, bob_and, charlie, alice_dm, charlie_dm) = setup_users_and_dms(&env).await;
    let mut ws_a = env.connect_ws(&alice, proto::Platform::Linux).await;
    let mut ws_bi = env.connect_ws(&bob_ios, proto::Platform::Ios).await;

    // Act & Assert 1: deterministic glare tie-breaking
    if alice.0 < bob_ios.0 {
        verify_glare(&mut ws_a, &mut ws_bi, alice_dm).await;
    } else {
        verify_glare(&mut ws_bi, &mut ws_a, alice_dm).await;
    }

    // Act & Assert 2: register push tokens, verify ring/busy, answer/hangup, reject, timeout & block
    let _tok_ios = env
        .api(
            Method::PUT,
            "/api/v1/devices/current/push-token",
            Some(&bob_ios.2),
            json!({"push_token": null, "voip_push_token": "voip_bob_ios"}),
        )
        .await;
    let _tok_and = env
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
    env.teardown().await;
}

async fn verify_glare(ws_lo: &mut WsConn, ws_hi: &mut WsConn, dm: Uuid) {
    ws_hi.send(10, call_invite_body("c_hi", dm)).await;
    ws_lo.expect_call("invite", "c_hi", "").await;
    ws_lo.send(11, call_invite_body("c_lo", dm)).await;
    ws_hi.expect_call("cancel", "c_hi", "GLARE_LOST").await;
    ws_hi.expect_call("invite", "c_lo", "").await;
    let cancel = proto::CallCancel {
        call_id: "c_lo".into(),
        reason: "CANCELED".into(),
    };
    ws_lo.send(12, Body::CallCancel(cancel)).await;
    ws_hi.expect_call("cancel", "c_lo", "").await;
}

async fn verify_ring_and_busy(
    env: &PushSignalingEnv,
    alice_dm: Uuid,
    charlie_dm: Uuid,
    ws: &mut [WsConn; 4],
) {
    env.pushes.lock().await.clear();
    ws[0].send(20, call_invite_body("c_multi", alice_dm)).await;
    ws[1].expect_call("invite", "c_multi", "").await;
    ws[2].expect_call("invite", "c_multi", "").await;
    assert_eq!(wait_pushes(&env.pushes, 2).await.len(), 2);
    ws[3].send(21, call_invite_body("c_busy", charlie_dm)).await;
    ws[3].expect_call("busy", "c_busy", "").await;
}

async fn verify_answer_and_hangup(env: &PushSignalingEnv, ios_dev: Uuid, ws: &mut [WsConn; 4]) {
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
    ws[0]
        .send(24, call_invite_body("c_rej_excl", alice_dm))
        .await;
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
                !matches!(b, Body::CallReject(r) if r.call_id == "c_rej_excl")
                    && !matches!(b, Body::CallCancel(c) if c.call_id == "c_rej_excl"),
                "rejecting device must not receive CallReject or sibling CallCancel echo"
            );
            cid == 221 && matches!(b, Body::Pong(p) if p.seq == 221)
        })
        .await;
}

async fn verify_timeout_45s(env: &PushSignalingEnv, alice_dm: Uuid, ws: &mut [WsConn; 4]) {
    ws[0].send(30, call_invite_body("c_to45", alice_dm)).await;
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
    env: &PushSignalingEnv,
    alice: &User,
    bob: &User,
    alice_dm: Uuid,
    ws: &mut [WsConn; 4],
) {
    let _block_res = env
        .api(
            Method::POST,
            "/api/v1/users/blocks",
            Some(&bob.2),
            json!({"blocked_user_id": alice.0}),
        )
        .await;
    env.pushes.lock().await.clear();
    ws[0].send(40, call_invite_body("c_blk", alice_dm)).await;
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

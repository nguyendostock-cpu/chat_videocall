//! Live PG18 integration test for Wave 4C.1A (`BLK-G3-P4-01` Server):
//! proves unified `server_msg_id` across `SendMessageAck`, DB, idempotent retry, and `RevokeMessage`,
//! plus intact `e2ee_ciphertext` preservation through `SyncWatermarks` and `FetchDeltaRange`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use chat_proto::v1::{self as proto, wire_payload::Body};
use serde_json::{Value, json};
use uuid::Uuid;

use common::ws_client::WsConn;
use common::{TestGateway, TestUser, spawn_test_gateway};

async fn create_e2ee_direct_room(gw: &TestGateway, alice: &TestUser, bob: &TestUser) -> Uuid {
    let resp = gw
        .http
        .post(format!("{}/api/v1/conversations", gw.base_url))
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .json(&json!({ "conv_type": "DIRECT", "member_user_ids": [bob.user_id] }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 201);
    let conv: Value = resp.json().await.unwrap();
    let cid = Uuid::parse_str(conv["id"].as_str().unwrap()).unwrap();

    let sk_url = format!(
        "{}/api/v1/e2ee/conversations/{cid}/sender-keys",
        gw.base_url
    );
    let sk_resp = gw
        .http
        .post(sk_url)
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .json(&json!({
            "key_generation": 1,
            "sframe_epoch": 1,
            "enable_e2ee": true,
            "enable_sframe": false,
            "distributions": [{
                "recipient_user_id": bob.user_id,
                "recipient_device_id": bob.device_id,
                "encrypted_sender_key_b64": STANDARD.encode(b"skd-e2ee-sync"),
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(sk_resp.status(), 201);
    cid
}

async fn send_and_wait_corr(ws: &mut WsConn, corr_id: u64, body: Body) -> Body {
    ws.send(corr_id, body).await;
    let mut out = None;
    ws.wait(|c, b| {
        if c == corr_id {
            out = Some(b.clone());
            return true;
        }
        false
    })
    .await;
    out.unwrap()
}

async fn send_e2ee_and_ack(
    ws: &mut WsConn,
    corr_id: u64,
    cid: Uuid,
    client_msg_id: Uuid,
    ciphertext: &[u8],
) -> proto::SendMessageAck {
    let req = Body::SendMessageRequest(proto::SendMessageRequest {
        conversation_id: cid.to_string(),
        client_msg_id: client_msg_id.to_string(),
        msg_type: proto::MessageType::Text as i32,
        body_text: String::new(),
        e2ee_ciphertext: ciphertext.to_vec(),
        ..Default::default()
    });
    match send_and_wait_corr(ws, corr_id, req).await {
        Body::SendMessageAck(ack) => ack,
        other => panic!("expected SendMessageAck for corr_id={corr_id}, got {other:?}"),
    }
}

async fn fetch_sync_watermarks(
    ws: &mut WsConn,
    corr_id: u64,
    cid: Uuid,
) -> proto::SyncWatermarksResponse {
    let req = Body::SyncWatermarksRequest(proto::SyncWatermarksRequest {
        rooms: vec![proto::RoomWatermark {
            conversation_id: cid.to_string(),
            client_epoch: 1,
            local_last_seq: 0,
        }],
        last_tombstone_id: 0,
        inline_delta_threshold: 20,
        last_edit_cursor_ms: 0,
    });
    match send_and_wait_corr(ws, corr_id, req).await {
        Body::SyncWatermarksResponse(resp) => resp,
        other => panic!("expected SyncWatermarksResponse, got {other:?}"),
    }
}

async fn fetch_delta_range(
    ws: &mut WsConn,
    corr_id: u64,
    cid: Uuid,
    from_seq: u64,
    to_seq: u64,
) -> proto::DeltaBatch {
    let req = Body::FetchDeltaRangeRequest(proto::FetchDeltaRangeRequest {
        conversation_id: cid.to_string(),
        timeline_epoch: 1,
        from_seq_inclusive: from_seq,
        to_seq_inclusive: to_seq,
        limit: 50,
    });
    match send_and_wait_corr(ws, corr_id, req).await {
        Body::DeltaBatch(batch) => batch,
        other => panic!("expected DeltaBatch, got {other:?}"),
    }
}

async fn revoke_e2ee_and_expect_ack(
    ws: &mut WsConn,
    corr_id: u64,
    cid: Uuid,
    ack: &proto::SendMessageAck,
) -> proto::RevokeMessageAck {
    let req = Body::RevokeMessageRequest(proto::RevokeMessageRequest {
        conversation_id: cid.to_string(),
        server_msg_id: ack.server_msg_id.clone(),
        original_created_at_ms: ack.created_at_ms,
        timeline_epoch: ack.timeline_epoch,
        seq_id: ack.seq_id,
    });
    match send_and_wait_corr(ws, corr_id, req).await {
        Body::RevokeMessageAck(rev) => rev,
        other => panic!("expected RevokeMessageAck (no 404), got {other:?}"),
    }
}

async fn assert_pg_message_matches_ack(
    gw: &TestGateway,
    cid: Uuid,
    ack: &proto::SendMessageAck,
    expected_ct: &[u8],
) {
    let sql = "SELECT server_msg_id, body_text, e2ee_ciphertext \
               FROM messages WHERE conversation_id = $1 AND seq_id = $2";
    let (db_msg_id, body, ct): (Uuid, Option<String>, Option<Vec<u8>>) = sqlx::query_as(sql)
        .bind(cid)
        .bind(i64::try_from(ack.seq_id).unwrap())
        .fetch_one(&gw.running.state.pool)
        .await
        .unwrap();
    assert_eq!(db_msg_id.to_string(), ack.server_msg_id);
    assert!(body.is_none());
    assert_eq!(ct.as_deref(), Some(expected_ct));
}

async fn wait_delivered_e2ee(ws_bob: &mut WsConn, expected_seq: u64) -> (String, Vec<u8>) {
    let mut delivered_id = String::new();
    let mut delivered_ct = Vec::new();
    ws_bob
        .wait(|_, b| match b {
            Body::MessageDeliver(d) => {
                if let Some(m) = d.message.as_ref() {
                    delivered_id.clone_from(&m.server_msg_id);
                    delivered_ct.clone_from(&m.e2ee_ciphertext);
                    return m.seq_id == expected_seq;
                }
                false
            }
            _ => false,
        })
        .await;
    (delivered_id, delivered_ct)
}

async fn verify_ciphertext_in_sync_and_delta(
    ws_bob: &mut WsConn,
    cid: Uuid,
    ack1: &proto::SendMessageAck,
    ack2: &proto::SendMessageAck,
    ct1: &[u8],
    ct2: &[u8],
) {
    let wm = fetch_sync_watermarks(ws_bob, 20, cid).await;
    let inline = &wm.statuses[0].inline_messages;
    assert_eq!(inline.len(), 2);
    assert_eq!(
        (
            &inline[0].server_msg_id,
            inline[0].e2ee_ciphertext.as_slice()
        ),
        (&ack1.server_msg_id, ct1)
    );
    assert!(inline[0].body_text.is_empty());
    assert_eq!(
        (
            &inline[1].server_msg_id,
            inline[1].e2ee_ciphertext.as_slice()
        ),
        (&ack2.server_msg_id, ct2)
    );

    let delta = fetch_delta_range(ws_bob, 21, cid, 1, 2).await;
    assert_eq!((delta.messages.len(), delta.has_more), (2, false));
    assert_eq!(
        (
            &delta.messages[0].server_msg_id,
            delta.messages[0].e2ee_ciphertext.as_slice()
        ),
        (&ack1.server_msg_id, ct1)
    );
    assert_eq!(
        (
            &delta.messages[1].server_msg_id,
            delta.messages[1].e2ee_ciphertext.as_slice()
        ),
        (&ack2.server_msg_id, ct2)
    );
}

async fn verify_revoke_and_post_revoke_sync(
    ws_alice: &mut WsConn,
    ws_bob: &mut WsConn,
    cid: Uuid,
    ack1: &proto::SendMessageAck,
    ct2: &[u8],
) {
    let rev_ack = revoke_e2ee_and_expect_ack(ws_alice, 30, cid, ack1).await;
    assert_eq!(
        (
            rev_ack.conversation_id.as_str(),
            rev_ack.server_msg_id.as_str()
        ),
        (cid.to_string().as_str(), ack1.server_msg_id.as_str())
    );
    assert!(rev_ack.revoked_at_ms > 0);

    let wm_after = fetch_sync_watermarks(ws_bob, 31, cid).await;
    assert!(
        wm_after
            .tombstones
            .iter()
            .any(|t| t.server_msg_id == ack1.server_msg_id)
    );
    let delta_after = fetch_delta_range(ws_bob, 32, cid, 1, 2).await;
    assert!(delta_after.messages[0].e2ee_ciphertext.is_empty());
    assert_eq!(delta_after.messages[1].e2ee_ciphertext.as_slice(), ct2);
}

#[tokio::test]
async fn e2ee_unified_server_msg_id_idempotency_revoke_and_ciphertext_sync_live_pg18() {
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let alice = gw.register_user("e2ee_sync_a").await;
    let bob = gw.register_user("e2ee_sync_b").await;
    let cid = create_e2ee_direct_room(&gw, &alice, &bob).await;

    let deps = Arc::clone(&gw.running.state.ws_deps);
    let mut ws_alice = WsConn::connect(
        Arc::clone(&deps),
        &alice.access_token,
        alice.device_id,
        proto::Platform::Linux,
    )
    .await;
    let mut ws_bob = WsConn::connect(
        deps,
        &bob.access_token,
        bob.device_id,
        proto::Platform::Linux,
    )
    .await;

    // 1. Send E2EE message #1 -> ACK server_msg_id matches PG18 and live fanout
    let client_msg_1 = Uuid::now_v7();
    let ct1 = b"E2EE_CIPHERTEXT_PAYLOAD_ALPHA_V1";
    let ack1 = send_e2ee_and_ack(&mut ws_alice, 10, cid, client_msg_1, ct1).await;
    assert_eq!(ack1.seq_id, 1);
    assert!(!ack1.is_duplicate);
    assert_pg_message_matches_ack(&gw, cid, &ack1, ct1).await;

    let (delivered_id, delivered_ct) = wait_delivered_e2ee(&mut ws_bob, 1).await;
    assert_eq!(delivered_id, ack1.server_msg_id);
    assert_eq!(delivered_ct.as_slice(), ct1);

    // 2. Duplicate retry with same client_msg_id returns identical server_msg_id & is_duplicate=true
    let ack1_dup = send_e2ee_and_ack(&mut ws_alice, 11, cid, client_msg_1, ct1).await;
    assert!(ack1_dup.is_duplicate);
    assert_eq!(ack1_dup.server_msg_id, ack1.server_msg_id);
    assert_eq!(ack1_dup.seq_id, ack1.seq_id);

    // 3. Send E2EE message #2
    let ct2 = b"E2EE_CIPHERTEXT_PAYLOAD_BETA_V1";
    let ack2 = send_e2ee_and_ack(&mut ws_alice, 12, cid, Uuid::now_v7(), ct2).await;
    assert_eq!(ack2.seq_id, 2);
    assert!(!ack2.is_duplicate);
    assert_pg_message_matches_ack(&gw, cid, &ack2, ct2).await;

    verify_ciphertext_in_sync_and_delta(&mut ws_bob, cid, &ack1, &ack2, ct1, ct2).await;
    verify_revoke_and_post_revoke_sync(&mut ws_alice, &mut ws_bob, cid, &ack1, ct2).await;

    ws_alice.close().await;
    ws_bob.close().await;
    gw.shutdown().await;
}

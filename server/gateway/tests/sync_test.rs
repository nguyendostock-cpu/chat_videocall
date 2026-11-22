//! Live PG18 integration tests for Binary WS messaging, idempotency, real-time fanout,
//! edit/revoke tombstones, watermark catchup, delta range & read receipts (`WP-09`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;

use chat_gateway::ws::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, WsFrameTransport, WsStreamFrame, codec,
    serve_websocket_session,
};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use common::{TestGateway, TestUser, spawn_test_gateway};

struct TestWsTransport {
    rx: mpsc::Receiver<WsStreamFrame>,
    tx: mpsc::Sender<WsStreamFrame>,
}

#[async_trait]
impl WsFrameTransport for TestWsTransport {
    async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>> {
        self.rx.recv().await.map(Ok)
    }

    async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String> {
        self.tx.send(frame).await.map_err(|err| err.to_string())
    }
}

struct WsClientHandle {
    tx: mpsc::Sender<WsStreamFrame>,
    rx: mpsc::Receiver<WsStreamFrame>,
    task: tokio::task::JoinHandle<()>,
}

impl WsClientHandle {
    async fn connect(gw: &TestGateway, user: &TestUser) -> Self {
        let (c2s_tx, c2s_rx) = mpsc::channel(64);
        let (s2c_tx, mut s2c_rx) = mpsc::channel(64);
        let mut transport = TestWsTransport {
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
                access_token: user.access_token.clone(),
                device_id: user.device_id.to_string(),
                platform: proto::Platform::Linux as i32,
                app_version: "0.1.0-test".to_owned(),
                supports_zstd: true,
                capabilities: Vec::new(),
            })),
        };
        let wire = codec::encode_envelope(1, 0, hello, false).unwrap();
        c2s_tx.send(WsStreamFrame::Binary(wire)).await.unwrap();
        let reply = recv_env(&mut s2c_rx).await;
        assert!(matches!(
            reply.payload.body,
            Some(wire_payload::Body::ServerHello(_))
        ));
        Self {
            tx: c2s_tx,
            rx: s2c_rx,
            task,
        }
    }

    async fn send(&self, corr_id: u64, body: wire_payload::Body) {
        let payload = proto::WirePayload { body: Some(body) };
        let wire = codec::encode_envelope(corr_id, 0, payload, true).unwrap();
        self.tx.send(WsStreamFrame::Binary(wire)).await.unwrap();
    }

    async fn recv_matching<F>(&mut self, mut predicate: F) -> DecodedEnvelope
    where
        F: FnMut(&DecodedEnvelope) -> bool,
    {
        for _ in 0..16 {
            let env = recv_env(&mut self.rx).await;
            if predicate(&env) {
                return env;
            }
        }
        panic!("did not receive expected WS envelope within 16 frames");
    }

    async fn close(self) {
        drop(self.tx);
        let _ = self.task.await;
    }
}

async fn recv_env(rx: &mut mpsc::Receiver<WsStreamFrame>) -> DecodedEnvelope {
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
        .await
        .expect("ws frame timeout")
        .expect("ws stream open");
    match frame {
        WsStreamFrame::Binary(bytes) => codec::decode_envelope(&bytes).expect("decode envelope"),
        other => panic!("expected Binary frame, got {other:?}"),
    }
}

async fn send_text_and_expect_ack(
    ws: &mut WsClientHandle,
    corr_id: u64,
    conv_id: &str,
    client_msg_id: String,
    body_text: &str,
) -> proto::SendMessageAck {
    ws.send(
        corr_id,
        wire_payload::Body::SendMessageRequest(proto::SendMessageRequest {
            conversation_id: conv_id.to_owned(),
            client_msg_id,
            msg_type: proto::MessageType::Text as i32,
            body_text: body_text.to_owned(),
            ..proto::SendMessageRequest::default()
        }),
    )
    .await;
    let env = ws.recv_matching(|e| e.correlation_id == corr_id).await;
    let Some(wire_payload::Body::SendMessageAck(ack)) = env.payload.body else {
        panic!("expected SendMessageAck for corr_id={corr_id}");
    };
    ack
}

async fn verify_edit_and_revoke(
    ws_alice: &mut WsClientHandle,
    conv_id: &str,
    ack1: &proto::SendMessageAck,
    ack2: &proto::SendMessageAck,
) {
    ws_alice
        .send(
            13,
            wire_payload::Body::EditMessageRequest(proto::EditMessageRequest {
                conversation_id: conv_id.to_owned(),
                server_msg_id: ack1.server_msg_id.clone(),
                original_created_at_ms: ack1.created_at_ms,
                new_body_text: "Edited body".to_owned(),
                timeline_epoch: ack1.timeline_epoch,
                seq_id: ack1.seq_id,
            }),
        )
        .await;
    let edit_env = ws_alice.recv_matching(|e| e.correlation_id == 13).await;
    assert!(matches!(
        edit_env.payload.body,
        Some(wire_payload::Body::EditMessageAck(_))
    ));

    ws_alice
        .send(
            14,
            wire_payload::Body::RevokeMessageRequest(proto::RevokeMessageRequest {
                conversation_id: conv_id.to_owned(),
                server_msg_id: ack2.server_msg_id.clone(),
                original_created_at_ms: ack2.created_at_ms,
                timeline_epoch: ack2.timeline_epoch,
                seq_id: ack2.seq_id,
            }),
        )
        .await;
    let rev_env = ws_alice.recv_matching(|e| e.correlation_id == 14).await;
    assert!(matches!(
        rev_env.payload.body,
        Some(wire_payload::Body::RevokeMessageAck(_))
    ));
}

async fn verify_watermark_sync(
    ws_alice: &mut WsClientHandle,
    ws_bob: &mut WsClientHandle,
    conv_id: &str,
    ack1: &proto::SendMessageAck,
    ack2: &proto::SendMessageAck,
) {
    ws_bob
        .send(
            15,
            wire_payload::Body::BatchReadAck(proto::BatchReadAck {
                cursors: vec![proto::ReadCursor {
                    conversation_id: conv_id.to_owned(),
                    timeline_epoch: 1,
                    last_read_seq_id: 2,
                }],
            }),
        )
        .await;
    let _ = ws_alice
        .recv_matching(|e| {
            matches!(
                e.payload.body,
                Some(wire_payload::Body::ReadReceiptBroadcast(_))
            )
        })
        .await;

    ws_bob
        .send(
            16,
            wire_payload::Body::SyncWatermarksRequest(proto::SyncWatermarksRequest {
                rooms: vec![proto::RoomWatermark {
                    conversation_id: conv_id.to_owned(),
                    client_epoch: 1,
                    local_last_seq: 0,
                }],
                last_tombstone_id: 0,
                inline_delta_threshold: 20,
                last_edit_cursor_ms: 0,
            }),
        )
        .await;
    let sync_env = ws_bob.recv_matching(|e| e.correlation_id == 16).await;
    let Some(wire_payload::Body::SyncWatermarksResponse(resp)) = sync_env.payload.body else {
        panic!("expected SyncWatermarksResponse");
    };
    assert_eq!(
        resp.statuses[0].directive,
        proto::SyncDirective::DeltaAvailable as i32
    );
    assert_eq!(resp.statuses[0].last_read_seq_id, 2);
    assert_eq!(resp.tombstones[0].server_msg_id, ack2.server_msg_id);
    assert!(
        resp.edited_messages
            .iter()
            .any(|m| m.server_msg_id == ack1.server_msg_id && m.body_text == "Edited body")
    );
}

async fn verify_delta_range_rbac(
    ws_bob: &mut WsClientHandle,
    ws_charlie: &mut WsClientHandle,
    conv_id: &str,
) {
    let delta_req = proto::FetchDeltaRangeRequest {
        conversation_id: conv_id.to_owned(),
        timeline_epoch: 1,
        from_seq_inclusive: 1,
        to_seq_inclusive: 2,
        limit: 50,
    };
    ws_bob
        .send(
            17,
            wire_payload::Body::FetchDeltaRangeRequest(delta_req.clone()),
        )
        .await;
    let delta_env = ws_bob.recv_matching(|e| e.correlation_id == 17).await;
    assert!(matches!(
        delta_env.payload.body,
        Some(wire_payload::Body::DeltaBatch(ref b)) if b.messages.len() == 2 && !b.has_more
    ));

    ws_charlie
        .send(18, wire_payload::Body::FetchDeltaRangeRequest(delta_req))
        .await;
    let err_env = ws_charlie.recv_matching(|e| e.correlation_id == 18).await;
    assert!(matches!(
        err_env.payload.body,
        Some(wire_payload::Body::ErrorFrame(ref ef))
            if ef.code == proto::ErrorCode::Forbidden as i32
    ));
}

#[tokio::test]
async fn messaging_seq_idempotency_edit_revoke_tombstone_and_watermark_catchup_live_pg() {
    // Arrange
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let alice = gw.register_user("sync_a").await;
    let bob = gw.register_user("sync_b").await;
    let charlie = gw.register_user("sync_c").await;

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
    let conv_id = dm["id"].as_str().unwrap().to_owned();

    let mut ws_alice = WsClientHandle::connect(&gw, &alice).await;
    let mut ws_bob = WsClientHandle::connect(&gw, &bob).await;
    let mut ws_charlie = WsClientHandle::connect(&gw, &charlie).await;

    // Act 1: Send + fanout + idempotent retry + msg 2
    let msg1_cid = Uuid::now_v7().to_string();
    let ack1 =
        send_text_and_expect_ack(&mut ws_alice, 10, &conv_id, msg1_cid.clone(), "Xin chao").await;
    assert_eq!(ack1.seq_id, 1);
    assert!(!ack1.is_duplicate);

    let deliver = ws_bob
        .recv_matching(|e| matches!(e.payload.body, Some(wire_payload::Body::MessageDeliver(_))))
        .await;
    assert!(matches!(
        deliver.payload.body,
        Some(wire_payload::Body::MessageDeliver(ref d))
            if d.message.as_ref().is_some_and(|m| m.seq_id == 1)
    ));

    let dup = send_text_and_expect_ack(&mut ws_alice, 11, &conv_id, msg1_cid, "Xin chao").await;
    assert!(dup.is_duplicate);
    assert_eq!(dup.server_msg_id, ack1.server_msg_id);

    let ack2 = send_text_and_expect_ack(
        &mut ws_alice,
        12,
        &conv_id,
        Uuid::now_v7().to_string(),
        "To revoke",
    )
    .await;
    assert_eq!(ack2.seq_id, 2);

    // Act 2..3: Edit/Revoke + Watermark catchup + DeltaRange RBAC
    verify_edit_and_revoke(&mut ws_alice, &conv_id, &ack1, &ack2).await;
    verify_watermark_sync(&mut ws_alice, &mut ws_bob, &conv_id, &ack1, &ack2).await;
    verify_delta_range_rbac(&mut ws_bob, &mut ws_charlie, &conv_id).await;

    ws_alice.close().await;
    ws_bob.close().await;
    ws_charlie.close().await;
    gw.shutdown().await;
}

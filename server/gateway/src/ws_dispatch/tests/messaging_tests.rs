//! Unit tests for `ws_dispatch` ping/presence, send/idempotency/fanout, typing/blocks, and tombstones.

use uuid::Uuid;

use chat_common::clock::Clock as _;
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::seq_allocator::MessageKind;
use chat_sync_engine::tombstone::InMemoryMessageRecord;

use crate::modules::blocks::BlocksRepository as _;
use crate::ws::{WsCommandDispatcher as _, codec};

use super::fixtures::{
    TestHarness, build_harness, make_session, register_hub_session, setup_direct_room,
    text_send_payload,
};

#[tokio::test]
async fn dispatch_handles_ping_and_presence_hooks() {
    // Arrange
    let h = build_harness();
    let alice_sess = make_session(Uuid::now_v7());
    let bob_sess = make_session(Uuid::now_v7());

    // Act
    h.dispatcher.on_connected(&alice_sess).await;
    h.dispatcher.on_connected(&bob_sess).await;
    let pong = h
        .dispatcher
        .dispatch(
            &alice_sess,
            1,
            proto::WirePayload {
                body: Some(wire_payload::Body::Ping(proto::Ping { seq: 9 })),
            },
        )
        .await
        .unwrap()
        .unwrap();

    // Assert
    assert_eq!(h.dispatcher.online_user_count(), 2);
    assert!(matches!(
        pong.body,
        Some(wire_payload::Body::Pong(proto::Pong { seq: 9, .. }))
    ));
    h.dispatcher.on_disconnected(&alice_sess).await;
    h.dispatcher.on_disconnected(&bob_sess).await;
    assert_eq!(h.dispatcher.online_user_count(), 0);
}

#[tokio::test]
async fn dispatch_handles_send_idempotency_and_fanout() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);
    h.dispatcher.on_connected(&alice_sess).await;
    h.dispatcher.on_connected(&bob_sess).await;

    // Act
    let payload = text_send_payload(conv_id, Uuid::now_v7(), "hello bob");
    let ack = h
        .dispatcher
        .dispatch(&alice_sess, 2, payload.clone())
        .await
        .unwrap()
        .unwrap();
    let delivered = bob_reg.receiver.recv().await.expect("bob MessageDeliver");
    let dup_ack = h
        .dispatcher
        .dispatch(&alice_sess, 3, payload)
        .await
        .unwrap()
        .unwrap();

    // Assert
    assert!(matches!(
        ack.body,
        Some(wire_payload::Body::SendMessageAck(ref a)) if a.seq_id == 1 && !a.is_duplicate
    ));
    assert!(matches!(
        codec::decode_envelope(&delivered.bytes)
            .unwrap()
            .payload
            .body,
        Some(wire_payload::Body::MessageDeliver(_))
    ));
    assert!(matches!(
        dup_ack.body,
        Some(wire_payload::Body::SendMessageAck(ref a)) if a.seq_id == 1 && a.is_duplicate
    ));
}

#[tokio::test]
async fn dispatch_handles_typing_and_blocks_enforcement() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);

    // Act
    h.dispatcher
        .dispatch(
            &alice_sess,
            4,
            proto::WirePayload {
                body: Some(wire_payload::Body::TypingIndicator(
                    proto::TypingIndicator {
                        conversation_id: conv_id.to_string(),
                        user_id: String::new(),
                        is_typing: true,
                    },
                )),
            },
        )
        .await
        .unwrap();
    let typing = bob_reg.receiver.recv().await.expect("bob TypingIndicator");
    h.blocks
        .block_user(alice, bob, h.clock.now_utc())
        .await
        .unwrap();
    let blocked = h
        .dispatcher
        .dispatch(
            &bob_sess,
            5,
            text_send_payload(conv_id, Uuid::now_v7(), "x"),
        )
        .await;

    // Assert
    assert!(matches!(
        codec::decode_envelope(&typing.bytes).unwrap().payload.body,
        Some(wire_payload::Body::TypingIndicator(ref t)) if t.is_typing
    ));
    assert!(matches!(blocked, Err(AppError::Forbidden)));
}

#[tokio::test]
async fn dispatch_handles_edit_and_revoke_tombstones() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let now_ms = h.clock.now_utc().timestamp_millis();
    let msg_id = Uuid::now_v7();
    seed_tombstone_msg(&h, conv_id, alice, msg_id).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);

    // Act
    let edit_ack = h
        .dispatcher
        .dispatch(&alice_sess, 10, edit_msg_payload(conv_id, msg_id, now_ms))
        .await
        .unwrap()
        .unwrap();
    let edit_event = bob_reg.receiver.recv().await.expect("MessageEditedEvent");
    let rev_ack = h
        .dispatcher
        .dispatch(&alice_sess, 11, revoke_msg_payload(conv_id, msg_id, now_ms))
        .await
        .unwrap()
        .unwrap();
    let revoke_event = bob_reg.receiver.recv().await.expect("MessageRevokedEvent");

    // Assert
    assert!(matches!(
        edit_ack.body,
        Some(wire_payload::Body::EditMessageAck(_))
    ));
    assert!(matches!(
        codec::decode_envelope(&edit_event.bytes)
            .unwrap()
            .payload
            .body,
        Some(wire_payload::Body::MessageEditedEvent(_))
    ));
    assert!(matches!(
        rev_ack.body,
        Some(wire_payload::Body::RevokeMessageAck(_))
    ));
    assert!(matches!(
        codec::decode_envelope(&revoke_event.bytes)
            .unwrap()
            .payload
            .body,
        Some(wire_payload::Body::MessageRevokedEvent(_))
    ));
}

fn edit_msg_payload(conv_id: Uuid, msg_id: Uuid, created_at_ms: i64) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::EditMessageRequest(
            proto::EditMessageRequest {
                conversation_id: conv_id.to_string(),
                server_msg_id: msg_id.to_string(),
                original_created_at_ms: created_at_ms,
                new_body_text: "edited".to_owned(),
                timeline_epoch: 1,
                seq_id: 1,
            },
        )),
    }
}

fn revoke_msg_payload(conv_id: Uuid, msg_id: Uuid, created_at_ms: i64) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::RevokeMessageRequest(
            proto::RevokeMessageRequest {
                conversation_id: conv_id.to_string(),
                server_msg_id: msg_id.to_string(),
                original_created_at_ms: created_at_ms,
                timeline_epoch: 1,
                seq_id: 1,
            },
        )),
    }
}

async fn seed_tombstone_msg(h: &TestHarness, conv_id: Uuid, sender: Uuid, msg_id: Uuid) {
    h.tombstones.insert_member(conv_id, sender, "OWNER").await;
    h.tombstones
        .insert_message(InMemoryMessageRecord {
            conversation_id: conv_id,
            timeline_epoch: 1,
            seq_id: 1,
            created_at: h.clock.now_utc(),
            server_msg_id: msg_id,
            sender_id: sender,
            msg_type: MessageKind::Text,
            body_text: Some("orig".to_owned()),
            media_id: None,
            media_object_key: None,
            media_thumbnail_object_key: None,
            edited_at: None,
            revoked_at: None,
        })
        .await;
}

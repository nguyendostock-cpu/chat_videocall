//! Unit tests for `ws_dispatch` media send validation and live fanout metadata mapping.

use uuid::Uuid;

use chat_common::clock::Clock as _;
use chat_common::error::AppError;
use chat_common::storage::StorageBackendKind;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::modules::media::{MediaKindDto, MediaRepository as _, MediaUsageScope, NewMediaObject};
use crate::ws::{WsCommandDispatcher as _, codec};

use super::fixtures::{
    TestHarness, build_harness, make_session, register_hub_session, setup_direct_room,
};

#[tokio::test]
async fn send_media_rejects_missing_unowned_cross_room_avatar_and_uploading_objects() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let missing_id = Uuid::now_v7();
    let uploading_id =
        seed_media_object(&h, alice, Some(conv_id), MediaUsageScope::Message, false).await;
    let other_uploader_id =
        seed_media_object(&h, bob, Some(conv_id), MediaUsageScope::Message, true).await;
    let other_room_id = seed_media_object(
        &h,
        alice,
        Some(Uuid::now_v7()),
        MediaUsageScope::Message,
        true,
    )
    .await;
    let avatar_id = seed_media_object(&h, alice, None, MediaUsageScope::Avatar, true).await;

    // Act & Assert: negative security cases (HRK-G3-01)
    let missing = h
        .dispatcher
        .dispatch(
            &alice_sess,
            20,
            media_send_payload(conv_id, Uuid::now_v7(), missing_id),
        )
        .await;
    assert!(matches!(missing, Err(AppError::NotFound)));

    let uploading = h
        .dispatcher
        .dispatch(
            &alice_sess,
            21,
            media_send_payload(conv_id, Uuid::now_v7(), uploading_id),
        )
        .await;
    assert!(matches!(
        uploading,
        Err(AppError::Conflict { ref message }) if message == "media upload is not completed"
    ));

    for (corr, bad_id) in [
        (22, other_uploader_id),
        (23, other_room_id),
        (24, avatar_id),
    ] {
        let res = h
            .dispatcher
            .dispatch(
                &alice_sess,
                corr,
                media_send_payload(conv_id, Uuid::now_v7(), bad_id),
            )
            .await;
        assert!(matches!(res, Err(AppError::Forbidden)));
    }
}

#[tokio::test]
async fn send_media_populates_complete_media_metadata_on_live_fanout() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);
    h.dispatcher.on_connected(&alice_sess).await;
    h.dispatcher.on_connected(&bob_sess).await;
    let valid_id =
        seed_media_object(&h, alice, Some(conv_id), MediaUsageScope::Message, true).await;

    // Act
    let ack = h
        .dispatcher
        .dispatch(
            &alice_sess,
            25,
            media_send_payload(conv_id, Uuid::now_v7(), valid_id),
        )
        .await
        .unwrap()
        .unwrap();
    let delivered = bob_reg.receiver.recv().await.expect("bob media deliver");

    // Assert
    assert!(matches!(
        ack.body,
        Some(wire_payload::Body::SendMessageAck(ref a)) if a.seq_id == 1
    ));
    let decoded = codec::decode_envelope(&delivered.bytes).unwrap();
    let deliver = match decoded.payload.body {
        Some(wire_payload::Body::MessageDeliver(d)) => Some(d),
        _ => None,
    }
    .expect("expected MessageDeliver");
    let meta = deliver.message.unwrap().media.unwrap();
    assert_eq!(meta.media_id, valid_id.to_string());
    assert_eq!(meta.file_name, "contract.png");
    assert_eq!(meta.mime_type, "image/png");
    assert_eq!(meta.size_bytes, 12_000);
    assert_eq!(meta.width, 1280);
    assert_eq!(meta.height, 720);
    assert!(meta.has_thumbnail);
}

#[tokio::test]
async fn send_e2ee_media_without_media_id_returns_invalid_input() {
    // Arrange
    let h = build_harness();
    let (alice, _bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest {
                conversation_id: conv_id.to_string(),
                client_msg_id: Uuid::now_v7().to_string(),
                msg_type: proto::MessageType::Media as i32,
                body_text: String::new(),
                media_id: String::new(),
                e2ee_ciphertext: b"ciphertext-envelope".to_vec(),
                ..proto::SendMessageRequest::default()
            },
        )),
    };

    // Act
    let res = h.dispatcher.dispatch(&alice_sess, 26, payload).await;

    // Assert
    assert!(matches!(res, Err(AppError::InvalidInput { .. })));
}

fn media_send_payload(conv_id: Uuid, client_msg_id: Uuid, media_id: Uuid) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest {
                conversation_id: conv_id.to_string(),
                client_msg_id: client_msg_id.to_string(),
                msg_type: proto::MessageType::Media as i32,
                media_id: media_id.to_string(),
                ..proto::SendMessageRequest::default()
            },
        )),
    }
}

async fn seed_media_object(
    h: &TestHarness,
    uploader_id: Uuid,
    conversation_id: Option<Uuid>,
    usage_scope: MediaUsageScope,
    ready: bool,
) -> Uuid {
    let media_id = Uuid::now_v7();
    let now = h.clock.now_utc();
    h.media
        .insert_media_object(&NewMediaObject {
            id: media_id,
            usage_scope,
            conversation_id,
            uploader_id,
            storage_backend: StorageBackendKind::LocalFs,
            object_key: format!("msg/2026-11-22/{media_id}"),
            thumbnail_object_key: Some(format!("msg/2026-11-22/{media_id}_thumb.webp")),
            file_name: "contract.png".to_owned(),
            declared_size_bytes: 12_345,
            sha256_hex: "a".repeat(64),
            thumbnail_sha256_hex: None,
            media_kind: MediaKindDto::Image,
            width: Some(1280),
            height: Some(720),
            expires_at: Some(now + chrono::Duration::days(14)),
            created_at: now,
            idempotency_key: None,
            is_encrypted: false,
        })
        .await
        .unwrap();
    if ready {
        h.media
            .mark_ready(media_id, "image/png", 12_000, now)
            .await
            .unwrap();
    }
    media_id
}

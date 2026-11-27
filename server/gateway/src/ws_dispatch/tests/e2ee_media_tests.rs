//! Unit tests for `SEC-W53-H01`, `SEC-W53-L01`, and `MAJ-W53-01` E2EE media send parity.

use uuid::Uuid;

use chat_common::clock::Clock as _;
use chat_common::error::AppError;
use chat_common::storage::StorageBackendKind;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::modules::e2ee::ConversationE2eeState;
use crate::modules::media::{MediaKindDto, MediaRepository as _, MediaUsageScope, NewMediaObject};
use crate::ws::{WsCommandDispatcher as _, codec};

use super::fixtures::{
    TestHarness, build_harness, make_session, register_hub_session, setup_direct_room,
    text_send_payload,
};

#[tokio::test]
async fn e2ee_room_rejects_plaintext_text_and_plaintext_media_sends() {
    let h = build_harness();
    let (alice, _bob, conv_id) = setup_direct_room(&h).await;
    enable_e2ee_room(&h, conv_id).await;
    let sess = make_session(alice);
    let media_id = seed_ready_media(&h, alice, conv_id, false, "photo.png", "image/png").await;

    let cases = [
        text_send_payload(conv_id, Uuid::now_v7(), "plaintext leak"),
        send_payload(conv_id, proto::MessageType::Media, "", Some(media_id), &[]),
        send_payload(
            conv_id,
            proto::MessageType::Media,
            "caption leak",
            Some(media_id),
            &[],
        ),
    ];
    for (idx, payload) in cases.into_iter().enumerate() {
        let res = h
            .dispatcher
            .dispatch(&sess, 100 + idx as u64, payload)
            .await;
        assert!(matches!(
            res,
            Err(AppError::InvalidInput { ref message })
                if message == "e2ee_ciphertext is required for TEXT and MEDIA messages in an E2EE conversation"
        ));
    }
}

#[tokio::test]
async fn send_enforces_encrypted_media_parity_in_both_plaintext_and_e2ee_paths() {
    let h = build_harness();
    let (alice, _bob, conv_id) = setup_direct_room(&h).await;
    let sess = make_session(alice);
    let plain_id = seed_ready_media(&h, alice, conv_id, false, "plain.png", "image/png").await;
    let enc_id = seed_ready_media(
        &h,
        alice,
        conv_id,
        true,
        "encrypted.bin",
        "application/octet-stream",
    )
    .await;

    let cases: &[(proto::MessageType, Uuid, &[u8], &str)] = &[
        (
            proto::MessageType::Media,
            enc_id,
            &[],
            "encrypted media object requires e2ee_ciphertext",
        ),
        (
            proto::MessageType::Media,
            plain_id,
            b"cipher",
            "E2EE media message requires an encrypted media object (is_encrypted=true)",
        ),
        (
            proto::MessageType::Text,
            enc_id,
            b"cipher",
            "media_id is only allowed when msg_type is MEDIA",
        ),
    ];
    for (idx, &(msg_type, mid, cipher, expected)) in cases.iter().enumerate() {
        let payload = send_payload(conv_id, msg_type, "", Some(mid), cipher);
        let res = h
            .dispatcher
            .dispatch(&sess, 104 + idx as u64, payload)
            .await;
        assert!(matches!(
            res,
            Err(AppError::InvalidInput { ref message }) if message == expected
        ));
    }
}

#[tokio::test]
async fn e2ee_media_send_with_encrypted_object_succeeds_and_scrubs_fanout_metadata() {
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    enable_e2ee_room(&h, conv_id).await;
    let (alice_sess, bob_sess) = (make_session(alice), make_session(bob));
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);
    h.dispatcher.on_connected(&alice_sess).await;
    h.dispatcher.on_connected(&bob_sess).await;

    // Seed legacy plaintext columns on an encrypted record to verify fanout scrubbing
    let enc_id =
        seed_ready_media(&h, alice, conv_id, true, "secret-passport.png", "image/png").await;
    let media_req = send_payload(
        conv_id,
        proto::MessageType::Media,
        "",
        Some(enc_id),
        b"e2ee-media",
    );
    let text_req = send_payload(conv_id, proto::MessageType::Text, "", None, b"e2ee-text");

    let media_ack = h
        .dispatcher
        .dispatch(&alice_sess, 107, media_req)
        .await
        .unwrap()
        .unwrap();
    let delivered = bob_reg.receiver.recv().await.expect("bob e2ee deliver");
    let text_ack = h
        .dispatcher
        .dispatch(&alice_sess, 108, text_req)
        .await
        .unwrap()
        .unwrap();

    assert!(matches!(
        media_ack.body,
        Some(wire_payload::Body::SendMessageAck(ref a)) if a.seq_id == 1
    ));
    assert!(matches!(
        text_ack.body,
        Some(wire_payload::Body::SendMessageAck(ref a)) if a.seq_id == 2
    ));
    let decoded = codec::decode_envelope(&delivered.bytes).unwrap();
    let deliver = match decoded.payload.body {
        Some(wire_payload::Body::MessageDeliver(d)) => Some(d),
        _ => None,
    }
    .expect("expected MessageDeliver");
    let meta = deliver.message.unwrap().media.unwrap();
    assert_eq!(meta.media_id, enc_id.to_string());
    assert_eq!(meta.file_name, "encrypted.bin");
    assert_eq!(meta.mime_type, "application/octet-stream");
    assert_eq!(meta.width, 0);
    assert_eq!(meta.height, 0);
    assert!(meta.has_thumbnail);
}

async fn enable_e2ee_room(h: &TestHarness, conv_id: Uuid) {
    h.e2ee
        .set_conversation_e2ee(
            conv_id,
            ConversationE2eeState {
                e2ee_enabled: true,
                sframe_enabled: false,
                current_sframe_epoch: 0,
            },
        )
        .await;
}

fn send_payload(
    conv_id: Uuid,
    msg_type: proto::MessageType,
    body_text: &str,
    media_id: Option<Uuid>,
    e2ee_ciphertext: &[u8],
) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest {
                conversation_id: conv_id.to_string(),
                client_msg_id: Uuid::now_v7().to_string(),
                msg_type: msg_type as i32,
                body_text: body_text.to_owned(),
                media_id: media_id.map_or_else(String::new, |id| id.to_string()),
                e2ee_ciphertext: e2ee_ciphertext.to_vec(),
                ..proto::SendMessageRequest::default()
            },
        )),
    }
}

async fn seed_ready_media(
    h: &TestHarness,
    uploader_id: Uuid,
    conversation_id: Uuid,
    is_encrypted: bool,
    file_name: &str,
    detected_mime: &str,
) -> Uuid {
    let media_id = Uuid::now_v7();
    let now = h.clock.now_utc();
    h.media
        .insert_media_object(&NewMediaObject {
            id: media_id,
            usage_scope: MediaUsageScope::Message,
            conversation_id: Some(conversation_id),
            uploader_id,
            storage_backend: StorageBackendKind::LocalFs,
            object_key: format!("msg/2026-11-22/{media_id}"),
            thumbnail_object_key: Some(format!("msg/2026-11-22/{media_id}_thumb")),
            file_name: file_name.to_owned(),
            declared_size_bytes: 4_096,
            sha256_hex: "a".repeat(64),
            thumbnail_sha256_hex: None,
            media_kind: MediaKindDto::Image,
            width: Some(1920),
            height: Some(1080),
            expires_at: Some(now + chrono::Duration::days(14)),
            created_at: now,
            idempotency_key: None,
            is_encrypted,
        })
        .await
        .unwrap();
    h.media
        .mark_ready(media_id, detected_mime, 4_096, now)
        .await
        .unwrap();
    media_id
}

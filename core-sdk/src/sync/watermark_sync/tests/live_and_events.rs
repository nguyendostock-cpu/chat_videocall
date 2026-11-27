//! Live gap-fill delta pull, live `ConversationEvent`, and `UserBlockSyncEvent` tests.

use std::sync::{Arc, RwLock};

use tokio::sync::mpsc;

use chat_proto::v1 as proto;

use crate::storage::PageDirection;
use crate::transport::SdkEvent;

use super::super::WatermarkSyncEngine;
use super::fixtures::{MockSyncTransport, make_proto_msg, seed_conv, setup_storage};

#[tokio::test]
async fn fill_live_gap_pulls_missing_seq_range_and_advances_cursor() {
    // Arrange
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-live-gap", 1, 10).await;
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx));
    let transport = Arc::new(MockSyncTransport::default());
    transport.add_delta_batch(
        "room-live-gap",
        1,
        11,
        proto::DeltaBatch {
            conversation_id: "room-live-gap".to_owned(),
            timeline_epoch: 1,
            messages: vec![
                make_proto_msg("room-live-gap", 1, 11, "missing 11"),
                make_proto_msg("room-live-gap", 1, 12, "missing 12"),
            ],
            next_from_seq: 13,
            has_more: false,
        },
    );
    let live_seq_13 = make_proto_msg("room-live-gap", 1, 13, "live 13");

    // Act
    let gap_req = engine
        .apply_live_message(&live_seq_13, 20_000)
        .await
        .expect("apply live")
        .expect("gap must be detected");
    let pulled = engine
        .fill_live_gap(transport.as_ref(), &gap_req, live_seq_13.seq_id, 20_050)
        .await
        .expect("fill live gap");
    let timeline = storage
        .reader()
        .get_messages_page("room-live-gap", None, PageDirection::Older, 10)
        .await
        .expect("timeline");
    let sync_state = storage
        .reader()
        .get_sync_state("room-live-gap")
        .await
        .expect("sync state")
        .expect("present");
    let mut upserted_seqs = Vec::new();
    while let Ok(ev) = ev_rx.try_recv() {
        if let SdkEvent::MessageUpserted {
            seq_id: Some(s), ..
        } = ev
        {
            upserted_seqs.push(s);
        }
    }

    // Assert
    assert_eq!(pulled, 2);
    assert_eq!(sync_state.local_last_seq, 13);
    assert_eq!(timeline.len(), 3);
    assert!(upserted_seqs.contains(&11));
    assert!(upserted_seqs.contains(&12));
    assert!(upserted_seqs.contains(&13));
}

#[tokio::test]
async fn apply_live_conversation_and_user_block_events_persist_to_sqlite() {
    // Arrange
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-evt", 1, 1).await;
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx));

    // Act
    engine
        .apply_live_conversation_event(
            &proto::ConversationEvent {
                conversation_id: "room-evt".to_owned(),
                event_kind: "UPDATED".to_owned(),
                actor_user_id: "u1".to_owned(),
                target_user_id: String::new(),
                new_role: 0,
                new_title: "Renamed Live".to_owned(),
                timeline_epoch: 1,
                seq_id: 2,
            },
            Some("u1"),
            30_000,
        )
        .await
        .expect("updated evt");
    engine
        .apply_live_user_block_event(&proto::UserBlockSyncEvent {
            blocked_user_id: "u-spammer".to_owned(),
            is_blocked: true,
            updated_at_ms: 30_100,
        })
        .await
        .expect("block evt");

    let convs = storage
        .reader()
        .list_conversations(10, None)
        .await
        .expect("convs");
    let blocked = storage
        .reader()
        .get_user_cache("u-spammer")
        .await
        .expect("user cache")
        .expect("present");
    let mut events = Vec::new();
    while let Ok(ev) = ev_rx.try_recv() {
        events.push(ev);
    }

    // Assert
    assert_eq!(convs[0].title.as_deref(), Some("Renamed Live"));
    assert!(blocked.is_blocked);
    assert!(events.iter().any(|e| matches!(
        e,
        SdkEvent::ConversationUpserted { conversation_id } if conversation_id == "room-evt"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        SdkEvent::UserBlockSynced { blocked_user_id, is_blocked: true, .. }
            if blocked_user_id == "u-spammer"
    )));
}

#[tokio::test]
async fn apply_live_message_for_unknown_room_updates_header_unread_and_emits_conversation_upserted()
{
    // Arrange
    let (_dir, storage) = setup_storage();
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let current_user = Arc::new(RwLock::new(Some("user-b".to_owned())));
    let engine =
        WatermarkSyncEngine::new(storage.clone(), Some(ev_tx)).with_current_user_id(current_user);

    let mut inbound = make_proto_msg("dm-new-1", 1, 1, "Xin chào bạn mới");
    inbound.sender_id = "user-a".to_owned();
    let mut self_echo = make_proto_msg("dm-new-1", 1, 2, "Chào lại nhé");
    self_echo.sender_id = "user-b".to_owned();

    // Act
    let gap1 = engine
        .apply_live_message(&inbound, 40_000)
        .await
        .expect("inbound live");
    let conv_after_inbound = storage
        .reader()
        .get_conversation("dm-new-1")
        .await
        .expect("read")
        .expect("conv exists");
    let gap2 = engine
        .apply_live_message(&self_echo, 41_000)
        .await
        .expect("self echo live");
    let conv_after_echo = storage
        .reader()
        .get_conversation("dm-new-1")
        .await
        .expect("read")
        .expect("conv exists");
    let mut events = Vec::new();
    while let Ok(ev) = ev_rx.try_recv() {
        events.push(ev);
    }

    // Assert
    assert!(gap1.is_none());
    assert!(gap2.is_none());
    assert_eq!(conv_after_inbound.unread_count, 1);
    assert_eq!(conv_after_inbound.server_head_seq, 1);
    assert_eq!(
        conv_after_inbound.last_message_preview.as_deref(),
        Some("Xin chào bạn mới")
    );
    assert_eq!(conv_after_echo.unread_count, 1);
    assert_eq!(conv_after_echo.server_head_seq, 2);
    assert_eq!(conv_after_echo.last_read_seq_id, 2);
    assert_eq!(
        conv_after_echo.last_message_preview.as_deref(),
        Some("Chào lại nhé")
    );
    assert!(events.iter().any(|e| matches!(
        e,
        SdkEvent::ConversationUpserted { conversation_id } if conversation_id == "dm-new-1"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        SdkEvent::MessageUpserted { conversation_id, .. } if conversation_id == "dm-new-1"
    )));
}

#[tokio::test]
async fn update_room_sync_and_header_populates_preview_and_emits_conversation_upserted() {
    // Arrange
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-sync-hdr", 1, 0).await;
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx));
    let transport = Arc::new(MockSyncTransport::default());
    transport.set_sync_response(proto::SyncWatermarksResponse {
        statuses: vec![proto::RoomSyncStatus {
            conversation_id: "room-sync-hdr".to_owned(),
            directive: proto::SyncDirective::DeltaAvailable as i32,
            server_epoch: 1,
            server_head_seq: 1,
            min_retained_seq: 1,
            last_read_seq_id: 0,
            unread_count: 1,
            inline_messages: vec![make_proto_msg(
                "room-sync-hdr",
                1,
                1,
                "Tin nhắn đầu tiên sau khi online",
            )],
            has_more_delta: false,
        }],
        ..proto::SyncWatermarksResponse::default()
    });

    // Act
    let summary = engine
        .sync_all(transport.as_ref(), 50_000)
        .await
        .expect("sync");
    let conv = storage
        .reader()
        .get_conversation("room-sync-hdr")
        .await
        .expect("read")
        .expect("conv exists");
    let mut saw_conv_upsert = false;
    while let Ok(ev) = ev_rx.try_recv() {
        if matches!(
            ev,
            SdkEvent::ConversationUpserted { ref conversation_id } if conversation_id == "room-sync-hdr"
        ) {
            saw_conv_upsert = true;
        }
    }

    // Assert
    assert_eq!(summary.messages_persisted, 1);
    assert_eq!(conv.unread_count, 1);
    assert_eq!(
        conv.last_message_preview.as_deref(),
        Some("Tin nhắn đầu tiên sau khi online")
    );
    assert!(saw_conv_upsert);
}

#[derive(Debug)]
struct StaticMediaDecryptor;

#[async_trait::async_trait]
impl crate::sync::InboundE2eeDecryptor for StaticMediaDecryptor {
    async fn decrypt_incoming(
        &self,
        item: &proto::MessageItem,
    ) -> crate::sync::InboundDecryptResult {
        if item.e2ee_ciphertext == b"desync" {
            return crate::sync::InboundDecryptResult::Desync {
                reason: "SenderKeyMissing".to_owned(),
            };
        }
        crate::sync::InboundDecryptResult::Plaintext(
            String::from_utf8(item.e2ee_ciphertext.clone()).expect("utf8"),
        )
    }
}

fn make_e2ee_media_proto_item(seq_id: u64, ct: Vec<u8>) -> proto::MessageItem {
    let mut item = make_proto_msg("room-e2ee-sync", 1, seq_id, "");
    item.msg_type = proto::MessageType::Media as i32;
    item.media = Some(proto::MediaMetadata {
        media_id: "srv-med-1".to_owned(),
        file_name: "encrypted.bin".to_owned(),
        mime_type: "application/octet-stream".to_owned(),
        size_bytes: 4133,
        width: 0,
        height: 0,
        has_thumbnail: true,
    });
    item.e2ee_ciphertext = ct;
    item
}

fn sample_sync_e2ee_payload() -> crate::sync::outbox::e2ee_media_meta::E2eeMediaCipherPayload {
    use crate::sync::outbox::e2ee_media_meta::{
        E2EE_MEDIA_PAYLOAD_VERSION, E2eeMediaCipherPayload,
    };
    E2eeMediaCipherPayload {
        v: E2EE_MEDIA_PAYLOAD_VERSION,
        caption: "Ảnh bảo mật".to_owned(),
        file_name: "sunset.png".to_owned(),
        mime_type: "image/png".to_owned(),
        plaintext_size_bytes: 4096,
        width: Some(1280),
        height: Some(720),
        has_thumbnail: true,
        file_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned(),
        nonce_prefix_b64: "AAAAAAAAAAA=".to_owned(),
        plaintext_sha256: "a".repeat(64),
        ciphertext_sha256: "b".repeat(64),
        thumb_key_b64: Some("BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=".to_owned()),
        thumb_nonce_prefix_b64: Some("BBBBBBBBBBB=".to_owned()),
        thumb_plaintext_sha256: Some("c".repeat(64)),
        thumb_ciphertext_sha256: Some("d".repeat(64)),
    }
}

#[tokio::test]
async fn watermark_sync_applies_e2ee_media_payload_and_desync_preview() {
    use crate::sync::outbox::e2ee_media_meta::extract_local_e2ee_media_payload;

    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-e2ee-sync", 1, 0).await;
    let engine = WatermarkSyncEngine::new(storage.clone(), None)
        .with_e2ee_decryptor(Arc::new(StaticMediaDecryptor));

    let media_item = make_e2ee_media_proto_item(
        1,
        serde_json::to_vec(&sample_sync_e2ee_payload()).expect("json"),
    );
    let _ = engine
        .apply_live_message(&media_item, 60_000)
        .await
        .expect("ok");

    let row = storage
        .reader()
        .get_message_by_server_id("room-e2ee-sync", &media_item.server_msg_id)
        .await
        .expect("q")
        .expect("row");
    assert_eq!(row.body_text.as_deref(), Some("Ảnh bảo mật"));
    let parsed = extract_local_e2ee_media_payload(&row.metadata_json).expect("e2ee_media");
    assert_eq!(
        (parsed.file_name.as_str(), parsed.mime_type.as_str()),
        ("sunset.png", "image/png")
    );
    assert!(row.metadata_json.contains("\"e2ee\":true"));
    let conv_ok = storage
        .reader()
        .get_conversation("room-e2ee-sync")
        .await
        .expect("q")
        .expect("c");
    assert_eq!(
        conv_ok.last_message_preview.as_deref(),
        Some("\u{001F}p1|media|image|Ảnh bảo mật")
    );

    let desync_item = make_e2ee_media_proto_item(2, b"desync".to_vec());
    let _ = engine
        .apply_live_message(&desync_item, 61_000)
        .await
        .expect("desync");
    let conv_ds = storage
        .reader()
        .get_conversation("room-e2ee-sync")
        .await
        .expect("q")
        .expect("c");
    assert_eq!(
        conv_ds.last_message_preview.as_deref(),
        Some("\u{001F}p1|e2ee|desync")
    );
}

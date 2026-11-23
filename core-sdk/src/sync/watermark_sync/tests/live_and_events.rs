//! Live gap-fill delta pull, live `ConversationEvent`, and `UserBlockSyncEvent` tests.

use std::sync::Arc;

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

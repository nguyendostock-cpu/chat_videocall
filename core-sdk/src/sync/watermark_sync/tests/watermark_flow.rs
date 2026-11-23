//! Tests for 4-branch watermark planning, edits/tombstones, gap markers, and epoch resets.

use std::sync::Arc;

use tokio::sync::mpsc;

use chat_proto::v1 as proto;

use crate::storage::{LocalStorage, MessageRow, PageDirection};
use crate::transport::{SdkEvent, TimelineMarkerKind};

use super::super::domain::{
    LiveMessageAdvance, RoomSyncPlan, plan_live_message_advance, plan_room_sync,
};
use super::super::{META_LAST_EDIT_CURSOR_MS, META_LAST_TOMBSTONE_ID, WatermarkSyncEngine};
use super::fixtures::{
    MockSyncTransport, build_edit_tombstone_remove_response, configure_epoch_reset_mock,
    configure_gap_expired_mock, count_marker_events, fts_hit_count, make_proto_msg, seed_conv,
    seed_text_record, setup_storage,
};

#[test]
fn domain_plan_room_sync_covers_all_4_deterministic_branches_and_live_gap_detection() {
    // Arrange
    let base = proto::RoomSyncStatus {
        conversation_id: "r1".to_owned(),
        server_epoch: 2,
        server_head_seq: 60,
        min_retained_seq: 50,
        ..proto::RoomSyncStatus::default()
    };
    let s_up = proto::RoomSyncStatus {
        directive: proto::SyncDirective::UpToDate as i32,
        ..base.clone()
    };
    let s_delta = proto::RoomSyncStatus {
        directive: proto::SyncDirective::DeltaAvailable as i32,
        ..base.clone()
    };
    let s_gap = proto::RoomSyncStatus {
        directive: proto::SyncDirective::SyncGapExpired as i32,
        ..base.clone()
    };
    let s_epoch = proto::RoomSyncStatus {
        directive: proto::SyncDirective::TimelineEpochReset as i32,
        ..base
    };
    let pushed = make_proto_msg("r1", 1, 105, "live");

    // Act & Assert
    assert_eq!(
        plan_room_sync(&s_up, 40),
        RoomSyncPlan::UpToDate { local_last_seq: 40 }
    );
    assert_eq!(
        plan_room_sync(&s_delta, 40),
        RoomSyncPlan::DeltaAvailable {
            initial_cursor: 40,
            min_pull_floor: 41
        }
    );
    assert_eq!(
        plan_room_sync(&s_gap, 40),
        RoomSyncPlan::SyncGapExpired {
            marker_seq: 49,
            min_pull_floor: 50
        }
    );
    assert_eq!(
        plan_room_sync(&s_epoch, 40),
        RoomSyncPlan::TimelineEpochReset {
            initial_cursor: 49,
            min_pull_floor: 50
        }
    );
    assert!(matches!(
        plan_live_message_advance(&pushed, 1, 102),
        LiveMessageAdvance::GapDetected(req)
            if req.from_seq_inclusive == 103 && req.to_seq_inclusive == 104
    ));
}

#[tokio::test]
async fn sync_handles_edited_messages_tombstones_removed_rooms_and_system_events() {
    // Arrange
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-keep", 1, 2).await;
    seed_conv(&storage, "room-kicked", 1, 5).await;
    let seed_msgs = vec![
        seed_text_record(
            "room-keep",
            "srv-edit",
            "cli-edit",
            1,
            1,
            "đồng hồ cũ kỹ",
            1_100,
        ),
        seed_text_record(
            "room-keep",
            "srv-revoke",
            "cli-revoke",
            1,
            2,
            "bí mật cần thu hồi",
            1_200,
        ),
    ];
    let _ = storage
        .writer()
        .upsert_messages_batch(seed_msgs)
        .await
        .expect("seed");
    let (ev_tx, mut ev_rx) = mpsc::channel(64);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx));
    let transport = Arc::new(MockSyncTransport::default());
    transport.set_sync_response(build_edit_tombstone_remove_response());

    // Act
    let summary = engine
        .sync_all(transport.as_ref(), 6_000)
        .await
        .expect("sync");
    let mut events = Vec::new();
    while let Ok(ev) = ev_rx.try_recv() {
        events.push(ev);
    }

    // Assert
    assert_eq!(
        (
            summary.conversations_removed,
            summary.tombstones_applied,
            summary.edited_applied
        ),
        (1, 1, 1)
    );
    assert!(events.iter().any(|e| matches!(e, SdkEvent::ConversationRemoved { conversation_id } if conversation_id == "room-kicked")));
    assert!(events.iter().any(|e| matches!(e, SdkEvent::ConversationMembersChanged { conversation_id } if conversation_id == "room-keep")));
    assert_edit_tombstone_sqlite_state(&storage).await;
}

#[tokio::test]
async fn sync_gap_expired_inserts_idempotent_marker_and_preserves_old_history() {
    // Arrange
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-gap", 1, 10).await;
    let old = seed_text_record(
        "room-gap",
        "srv-old-10",
        "cli-old-10",
        1,
        10,
        "old seq 10",
        1_000,
    );
    let _ = storage
        .writer()
        .insert_message(old)
        .await
        .expect("seed old");
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx));
    let transport = Arc::new(MockSyncTransport::default());
    configure_gap_expired_mock(&transport);

    // Act: run sync twice to confirm marker idempotency
    let first = engine
        .sync_all(transport.as_ref(), 7_000)
        .await
        .expect("first");
    let second = engine
        .sync_all(transport.as_ref(), 7_500)
        .await
        .expect("second");
    let timeline = storage
        .reader()
        .get_messages_page("room-gap", None, PageDirection::Older, 20)
        .await
        .expect("timeline");
    let sync_state = storage
        .reader()
        .get_sync_state("room-gap")
        .await
        .expect("state")
        .expect("present");
    let marker_events = count_marker_events(&mut ev_rx, TimelineMarkerKind::SyncGapExpired);

    // Assert
    assert_eq!(
        (
            first.gap_markers_inserted,
            second.gap_markers_inserted,
            marker_events
        ),
        (1, 0, 1)
    );
    assert_eq!((sync_state.local_last_seq, timeline.len()), (52, 5));
    assert_eq!(
        (
            timeline[3].msg_type.as_str(),
            timeline[3].seq_id,
            timeline[3].seq_sub_order
        ),
        ("SYSTEM_SYNC_GAP", Some(49), 1)
    );
    assert_eq!(timeline[4].seq_id, Some(10));
}

#[tokio::test]
async fn timeline_epoch_reset_inserts_marker_at_epoch_seq_0_and_pulls_new_epoch_messages() {
    // Arrange (gate-2-critique.md §5 #3)
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-epoch", 1, 20).await;
    let old = seed_text_record(
        "room-epoch",
        "srv-e1-20",
        "cli-e1-20",
        1,
        20,
        "old epoch",
        1_000,
    );
    let _ = storage.writer().insert_message(old).await.expect("seed e1");
    let engine = WatermarkSyncEngine::new(storage.clone(), None);
    let transport = Arc::new(MockSyncTransport::default());
    configure_epoch_reset_mock(&transport);

    // Act
    let summary = engine
        .sync_all(transport.as_ref(), 9_000)
        .await
        .expect("sync");
    let timeline = storage
        .reader()
        .get_messages_page("room-epoch", None, PageDirection::Older, 20)
        .await
        .expect("timeline");
    let state = storage
        .reader()
        .get_sync_state("room-epoch")
        .await
        .expect("state")
        .expect("present");
    let delta_reqs = transport.captured_delta_requests.lock().expect("lock");

    // Assert
    assert_eq!(
        (
            summary.epoch_resets_applied,
            state.timeline_epoch,
            state.local_last_seq
        ),
        (1, 2, 12)
    );
    assert_eq!(
        (
            delta_reqs.len(),
            delta_reqs[0].timeline_epoch,
            delta_reqs[0].from_seq_inclusive,
            delta_reqs[0].to_seq_inclusive
        ),
        (1, 2, 11, 12)
    );
    assert_epoch_reset_timeline(&timeline);
}

async fn assert_edit_tombstone_sqlite_state(storage: &LocalStorage) {
    let convs = storage
        .reader()
        .list_conversations(20, None)
        .await
        .expect("list convs");
    assert_eq!((convs.len(), convs[0].id.as_str()), (1, "room-keep"));
    assert_eq!(fts_hit_count(storage, "room-keep", "dong ho").await, 0);
    assert_eq!(fts_hit_count(storage, "room-keep", "dong bo").await, 1);
    assert_eq!(fts_hit_count(storage, "room-keep", "bi mat").await, 0);
    let tomb_meta = storage
        .reader()
        .get_local_meta(META_LAST_TOMBSTONE_ID)
        .await
        .expect("meta");
    let edit_meta = storage
        .reader()
        .get_local_meta(META_LAST_EDIT_CURSOR_MS)
        .await
        .expect("meta");
    assert_eq!(
        (tomb_meta.as_deref(), edit_meta.as_deref()),
        (Some("42"), Some("4500"))
    );
    let members = storage
        .reader()
        .get_conversation_members("room-keep")
        .await
        .expect("members");
    assert_eq!(
        (
            members.len(),
            members[0].user_id.as_str(),
            members[0].role.as_str()
        ),
        (1, "u-new", "ADMIN")
    );
}

fn assert_epoch_reset_timeline(timeline: &[MessageRow]) {
    assert_eq!(timeline.len(), 4);
    assert_eq!(
        (timeline[0].timeline_epoch, timeline[0].seq_id),
        (2, Some(12))
    );
    assert_eq!(
        (timeline[1].timeline_epoch, timeline[1].seq_id),
        (2, Some(11))
    );
    assert_eq!(
        (
            timeline[2].msg_type.as_str(),
            timeline[2].timeline_epoch,
            timeline[2].seq_id,
            timeline[2].seq_sub_order
        ),
        ("SYSTEM_EPOCH_RESET", 2, Some(0), 1)
    );
    assert_eq!(
        (timeline[3].timeline_epoch, timeline[3].seq_id),
        (1, Some(20))
    );
}

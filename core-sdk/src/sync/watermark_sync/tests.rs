//! Unit tests for `watermark_sync/` pure 4-branch `domain.rs` and end-to-end `SQLite` sync engine.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use tempfile::tempdir;
use tokio::sync::mpsc;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord, PageDirection, SyncStateRow,
};
use crate::transport::{CoreErrorCode, SdkEvent, TimelineMarkerKind, TransportError, WsTransport};

use super::domain::{LiveMessageAdvance, RoomSyncPlan, plan_live_message_advance, plan_room_sync};
use super::{META_LAST_EDIT_CURSOR_MS, META_LAST_TOMBSTONE_ID, WatermarkSyncEngine};

#[derive(Debug, Default)]
struct MockSyncTransport {
    sync_response: Mutex<Option<proto::SyncWatermarksResponse>>,
    delta_batches: Mutex<HashMap<(String, u32, u64), proto::DeltaBatch>>,
    captured_sync_requests: Mutex<Vec<proto::SyncWatermarksRequest>>,
    captured_delta_requests: Mutex<Vec<proto::FetchDeltaRangeRequest>>,
}

impl MockSyncTransport {
    fn set_sync_response(&self, resp: proto::SyncWatermarksResponse) {
        *self.sync_response.lock().expect("lock") = Some(resp);
    }

    fn add_delta_batch(&self, conv_id: &str, epoch: u32, from_seq: u64, batch: proto::DeltaBatch) {
        self.delta_batches
            .lock()
            .expect("lock")
            .insert((conv_id.to_owned(), epoch, from_seq), batch);
    }
}

#[async_trait]
impl WsTransport for MockSyncTransport {
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        match payload.body {
            Some(wire_payload::Body::SyncWatermarksRequest(req)) => {
                self.captured_sync_requests.lock().expect("lock").push(req);
                let resp = self
                    .sync_response
                    .lock()
                    .expect("lock")
                    .clone()
                    .expect("mock sync response configured");
                Ok(proto::WirePayload {
                    body: Some(wire_payload::Body::SyncWatermarksResponse(resp)),
                })
            }
            Some(wire_payload::Body::FetchDeltaRangeRequest(req)) => {
                let key = (
                    req.conversation_id.clone(),
                    req.timeline_epoch,
                    req.from_seq_inclusive,
                );
                self.captured_delta_requests.lock().expect("lock").push(req);
                let batch = self
                    .delta_batches
                    .lock()
                    .expect("lock")
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| proto::DeltaBatch {
                        conversation_id: key.0,
                        timeline_epoch: key.1,
                        messages: Vec::new(),
                        next_from_seq: key.2,
                        has_more: false,
                    });
                Ok(proto::WirePayload {
                    body: Some(wire_payload::Body::DeltaBatch(batch)),
                })
            }
            _ => Err(TransportError::new(CoreErrorCode::Internal, "unexpected")),
        }
    }

    async fn send_fire_and_forget(
        &self,
        _payload: proto::WirePayload,
    ) -> Result<(), TransportError> {
        Ok(())
    }
}

fn setup_storage() -> (tempfile::TempDir, LocalStorage) {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("sync_test.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open storage");
    (dir, storage)
}

fn seed_text_record(
    conv_id: &str,
    srv_id: &str,
    cli_id: &str,
    epoch: i64,
    seq: i64,
    body: &str,
    created_at_ms: i64,
) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: Some(srv_id.to_owned()),
        client_msg_id: cli_id.to_owned(),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: epoch,
        seq_id: Some(seq),
        seq_sub_order: 0,
        sender_id: "u1".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(body.to_owned()),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: "SENT".to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms,
    }
}

async fn seed_conv(storage: &LocalStorage, id: &str, epoch: i64, local_seq: i64) {
    storage
        .writer()
        .upsert_conversation(ConversationRow {
            id: id.to_owned(),
            conv_type: "GROUP".to_owned(),
            title: Some(format!("Room {id}")),
            avatar_media_id: None,
            my_role: "MEMBER".to_owned(),
            current_epoch: epoch,
            server_head_seq: local_seq,
            last_read_seq_id: 0,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: Some(1_000),
            updated_at_ms: 1_000,
        })
        .await
        .expect("upsert conv");
    storage
        .writer()
        .upsert_sync_state(SyncStateRow {
            conversation_id: id.to_owned(),
            timeline_epoch: epoch,
            local_last_seq: local_seq,
            gap_fill_from_seq: None,
            gap_fill_to_seq: None,
            sync_status: "IDLE".to_owned(),
            last_synced_at_ms: 1_000,
        })
        .await
        .expect("upsert sync state");
}

fn make_proto_msg(conv_id: &str, epoch: u32, seq: u64, body: &str) -> proto::MessageItem {
    proto::MessageItem {
        server_msg_id: format!("srv-{conv_id}-e{epoch}-s{seq}"),
        client_msg_id: format!("cli-{conv_id}-e{epoch}-s{seq}"),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: epoch,
        seq_id: seq,
        sender_id: "u1".to_owned(),
        msg_type: proto::MessageType::Text as i32,
        body_text: body.to_owned(),
        media: None,
        reply_to_msg_id: String::new(),
        created_at_ms: 10_000 + i64::try_from(seq).expect("seq fits"),
        edited_at_ms: 0,
        revoked_at_ms: 0,
        e2ee_ciphertext: Vec::new(),
        system_event: None,
    }
}

fn build_edit_tombstone_remove_response() -> proto::SyncWatermarksResponse {
    let mut sys_msg = make_proto_msg("room-keep", 1, 3, "");
    sys_msg.msg_type = proto::MessageType::SystemGroup as i32;
    sys_msg.system_event = Some(proto::ConversationEvent {
        conversation_id: "room-keep".to_owned(),
        event_kind: "MEMBER_ADDED".to_owned(),
        actor_user_id: "u1".to_owned(),
        target_user_id: "u-new".to_owned(),
        new_role: proto::MemberRole::Admin as i32,
        new_title: String::new(),
        timeline_epoch: 1,
        seq_id: 3,
    });
    proto::SyncWatermarksResponse {
        statuses: vec![proto::RoomSyncStatus {
            conversation_id: "room-keep".to_owned(),
            directive: proto::SyncDirective::DeltaAvailable as i32,
            server_epoch: 1,
            server_head_seq: 3,
            min_retained_seq: 1,
            last_read_seq_id: 2,
            unread_count: 1,
            inline_messages: vec![sys_msg],
            has_more_delta: false,
        }],
        tombstones: vec![proto::RevocationTombstone {
            conversation_id: "room-keep".to_owned(),
            server_msg_id: "srv-revoke".to_owned(),
            timeline_epoch: 1,
            seq_id: 2,
            revoked_by: "u1".to_owned(),
            revoked_at_ms: 5_000,
            tombstone_id: 42,
        }],
        server_tombstone_id: 42,
        discovered_conversation_ids: vec![],
        removed_conversation_ids: vec!["room-kicked".to_owned()],
        edited_messages: vec![proto::MessageItem {
            server_msg_id: "srv-edit".to_owned(),
            client_msg_id: "cli-edit".to_owned(),
            conversation_id: "room-keep".to_owned(),
            timeline_epoch: 1,
            seq_id: 1,
            sender_id: "u1".to_owned(),
            msg_type: proto::MessageType::Text as i32,
            body_text: "đồng bộ phiên bản mới".to_owned(),
            created_at_ms: 1_100,
            edited_at_ms: 4_500,
            ..proto::MessageItem::default()
        }],
        server_edit_cursor_ms: 4_500,
    }
}

fn configure_gap_expired_mock(transport: &MockSyncTransport) {
    transport.set_sync_response(proto::SyncWatermarksResponse {
        statuses: vec![proto::RoomSyncStatus {
            conversation_id: "room-gap".to_owned(),
            directive: proto::SyncDirective::SyncGapExpired as i32,
            server_epoch: 1,
            server_head_seq: 52,
            min_retained_seq: 50,
            last_read_seq_id: 10,
            unread_count: 3,
            inline_messages: vec![],
            has_more_delta: true,
        }],
        ..proto::SyncWatermarksResponse::default()
    });
    transport.add_delta_batch(
        "room-gap",
        1,
        50,
        proto::DeltaBatch {
            conversation_id: "room-gap".to_owned(),
            timeline_epoch: 1,
            messages: vec![
                make_proto_msg("room-gap", 1, 50, "ttl window 50"),
                make_proto_msg("room-gap", 1, 51, "ttl window 51"),
                make_proto_msg("room-gap", 1, 52, "ttl window 52"),
            ],
            next_from_seq: 53,
            has_more: false,
        },
    );
}

fn configure_epoch_reset_mock(transport: &MockSyncTransport) {
    transport.set_sync_response(proto::SyncWatermarksResponse {
        statuses: vec![proto::RoomSyncStatus {
            conversation_id: "room-epoch".to_owned(),
            directive: proto::SyncDirective::TimelineEpochReset as i32,
            server_epoch: 2,
            server_head_seq: 12,
            min_retained_seq: 11,
            last_read_seq_id: 0,
            unread_count: 2,
            inline_messages: vec![],
            has_more_delta: true,
        }],
        ..proto::SyncWatermarksResponse::default()
    });
    transport.add_delta_batch(
        "room-epoch",
        2,
        11,
        proto::DeltaBatch {
            conversation_id: "room-epoch".to_owned(),
            timeline_epoch: 2,
            messages: vec![
                make_proto_msg("room-epoch", 2, 11, "new epoch msg 11"),
                make_proto_msg("room-epoch", 2, 12, "new epoch msg 12"),
            ],
            next_from_seq: 13,
            has_more: false,
        },
    );
}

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

async fn fts_hit_count(storage: &LocalStorage, conv_id: &str, query: &str) -> usize {
    storage
        .reader()
        .search_messages_fts(query, Some(conv_id.to_owned()), 10, 0)
        .await
        .expect("fts query")
        .len()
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

fn count_marker_events(ev_rx: &mut mpsc::Receiver<SdkEvent>, kind: TimelineMarkerKind) -> usize {
    let mut count = 0_usize;
    while let Ok(ev) = ev_rx.try_recv() {
        if matches!(ev, SdkEvent::TimelineMarkerInserted { kind: k, .. } if k == kind) {
            count += 1;
        }
    }
    count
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

fn assert_epoch_reset_timeline(timeline: &[crate::storage::MessageRow]) {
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

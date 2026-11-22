use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::AppError;
use chat_proto::v1 as proto;

use super::{
    EDIT_CURSOR_LOOKBACK_MS, LateralInlineTarget, MAX_DELTA_PAGE_LIMIT, MAX_INLINE_HOT_ROOMS,
    MAX_WATERMARK_ROOMS, NormalizedReadCursor, SQL_FETCH_EDITED_MESSAGES_SINCE,
    SQL_FETCH_INLINE_MESSAGES_LATERAL, SQL_FETCH_TOMBSTONES_SINCE, SQL_UPDATE_MEMBER_READ_CURSOR,
    StoredMessageRow, StoredTombstoneRow, UserConversationState, WatermarkStore,
    WatermarkSyncService, classify_room_sync, compute_edit_lookback_ms, normalize_delta_limit,
    prepare_sorted_read_cursors,
};

#[derive(Debug, Default)]
struct MockWatermarkStore {
    conversations: Vec<UserConversationState>,
    messages: Vec<StoredMessageRow>,
    tombstones: Vec<StoredTombstoneRow>,
    lateral_calls: AtomicUsize,
    last_lateral_target_count: Mutex<usize>,
    last_lateral_target_ids: Mutex<Vec<Uuid>>,
    last_edit_since_ms: Mutex<Option<i64>>,
    recorded_read_acks: Mutex<Vec<NormalizedReadCursor>>,
}

#[async_trait]
impl WatermarkStore for Arc<MockWatermarkStore> {
    async fn fetch_user_conversations(
        &self,
        _user_id: Uuid,
    ) -> Result<Vec<UserConversationState>, AppError> {
        Ok(self.conversations.clone())
    }

    async fn fetch_inline_messages_lateral(
        &self,
        targets: &[LateralInlineTarget],
        per_room_limit: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        self.lateral_calls.fetch_add(1, Ordering::SeqCst);
        *self.last_lateral_target_count.lock().await = targets.len();
        *self.last_lateral_target_ids.lock().await =
            targets.iter().map(|t| t.conversation_id).collect();

        let mut result = Vec::new();
        let limit = usize::try_from(per_room_limit).unwrap();
        for target in targets {
            let mut room_msgs: Vec<StoredMessageRow> = self
                .messages
                .iter()
                .filter(|m| {
                    m.conversation_id == target.conversation_id
                        && u32::try_from(m.timeline_epoch).unwrap() == target.timeline_epoch
                        && u64::try_from(m.seq_id).unwrap() > target.local_last_seq
                })
                .cloned()
                .collect();
            room_msgs.sort_by_key(|m| m.seq_id);
            room_msgs.truncate(limit);
            result.extend(room_msgs);
        }
        Ok(result)
    }

    async fn fetch_tombstones_since(
        &self,
        conversation_ids: &[Uuid],
        last_tombstone_id: u64,
    ) -> Result<Vec<StoredTombstoneRow>, AppError> {
        let mut rows: Vec<StoredTombstoneRow> = self
            .tombstones
            .iter()
            .filter(|t| {
                conversation_ids.contains(&t.conversation_id)
                    && u64::try_from(t.id).unwrap() > last_tombstone_id
            })
            .cloned()
            .collect();
        rows.sort_by_key(|t| t.id);
        Ok(rows)
    }

    async fn fetch_edited_messages_since(
        &self,
        conversation_ids: &[Uuid],
        since_utc: DateTime<Utc>,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        *self.last_edit_since_ms.lock().await = Some(since_utc.timestamp_millis());
        let mut rows: Vec<StoredMessageRow> = self
            .messages
            .iter()
            .filter(|m| {
                conversation_ids.contains(&m.conversation_id)
                    && m.revoked_at.is_none()
                    && m.edited_at.is_some_and(|edited| edited >= since_utc)
            })
            .cloned()
            .collect();
        rows.sort_by_key(|m| (m.edited_at, m.seq_id));
        Ok(rows)
    }

    async fn apply_sorted_read_acks(
        &self,
        _user_id: Uuid,
        sorted_cursors: &[NormalizedReadCursor],
    ) -> Result<u64, AppError> {
        *self.recorded_read_acks.lock().await = sorted_cursors.to_vec();
        Ok(u64::try_from(sorted_cursors.len()).unwrap())
    }

    async fn is_conversation_member(
        &self,
        conversation_id: Uuid,
        _user_id: Uuid,
    ) -> Result<bool, AppError> {
        Ok(self
            .conversations
            .iter()
            .any(|c| c.conversation_id == conversation_id))
    }

    async fn fetch_delta_range_rows(
        &self,
        conversation_id: Uuid,
        timeline_epoch: u32,
        from_seq_inclusive: u64,
        to_seq_inclusive: u64,
        limit_plus_one: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        let mut rows: Vec<StoredMessageRow> = self
            .messages
            .iter()
            .filter(|m| {
                let seq = u64::try_from(m.seq_id).unwrap();
                m.conversation_id == conversation_id
                    && u32::try_from(m.timeline_epoch).unwrap() == timeline_epoch
                    && seq >= from_seq_inclusive
                    && (to_seq_inclusive == 0 || seq <= to_seq_inclusive)
            })
            .cloned()
            .collect();
        rows.sort_by_key(|m| m.seq_id);
        rows.truncate(usize::try_from(limit_plus_one).unwrap());
        Ok(rows)
    }
}

fn make_message_row(
    conv_id: Uuid,
    epoch: i32,
    seq_id: i64,
    created_at: DateTime<Utc>,
    edited_at: Option<DateTime<Utc>>,
) -> StoredMessageRow {
    StoredMessageRow {
        server_msg_id: Uuid::now_v7(),
        client_msg_id: Uuid::now_v7(),
        conversation_id: conv_id,
        timeline_epoch: epoch,
        seq_id,
        sender_id: Uuid::now_v7(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(format!("msg-{seq_id}")),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        created_at,
        edited_at,
        revoked_at: None,
        media_file_name: None,
        media_mime_type: None,
        media_size_bytes: None,
        media_width: None,
        media_height: None,
        media_has_thumbnail: None,
    }
}

fn make_conv_state(
    conv_id: Uuid,
    head_seq_id: i64,
    min_retained_seq_id: i64,
    last_message_at: DateTime<Utc>,
    last_read_seq_id: i64,
) -> UserConversationState {
    UserConversationState {
        conversation_id: conv_id,
        head_seq_id,
        min_retained_seq_id,
        timeline_epoch: 1,
        last_message_at: Some(last_message_at),
        last_read_seq_id,
        last_read_epoch: 1,
    }
}

fn make_tombstone_row(
    id: i64,
    conv_id: Uuid,
    seq_id: i64,
    revoked_at: DateTime<Utc>,
) -> StoredTombstoneRow {
    StoredTombstoneRow {
        id,
        conversation_id: conv_id,
        server_msg_id: Uuid::now_v7(),
        timeline_epoch: 1,
        seq_id,
        revoked_by: Some(Uuid::now_v7()),
        revoked_at,
    }
}

fn room_watermark(conv_id: Uuid, local_last_seq: u64) -> proto::RoomWatermark {
    proto::RoomWatermark {
        conversation_id: conv_id.to_string(),
        client_epoch: 1,
        local_last_seq,
    }
}

fn delta_req(conv_id: Uuid, from_seq: u64, limit: u32) -> proto::FetchDeltaRangeRequest {
    proto::FetchDeltaRangeRequest {
        conversation_id: conv_id.to_string(),
        timeline_epoch: 1,
        from_seq_inclusive: from_seq,
        to_seq_inclusive: 0,
        limit,
    }
}

fn build_15_hot_rooms(
    base_ts: DateTime<Utc>,
) -> (
    Vec<UserConversationState>,
    Vec<StoredMessageRow>,
    Vec<proto::RoomWatermark>,
    Vec<Uuid>,
) {
    let mut conversations = Vec::new();
    let mut messages = Vec::new();
    let mut client_rooms = Vec::new();
    let mut expected_top_10 = Vec::new();

    for idx in 0..15_i64 {
        let conv_id = Uuid::from_u128(100 + u128::try_from(idx).unwrap());
        let ts = base_ts + Duration::minutes(idx);
        conversations.push(make_conv_state(conv_id, 5, 1, ts, 2));
        for seq in 3..=5 {
            messages.push(make_message_row(conv_id, 1, seq, ts, None));
        }
        client_rooms.push(room_watermark(conv_id, 2));
        if idx >= 5 {
            expected_top_10.push(conv_id);
        }
    }
    expected_top_10.reverse();
    (conversations, messages, client_rooms, expected_top_10)
}

#[test]
fn classify_room_sync_proves_all_four_min_retained_seq_branches_zero_false_alarms() {
    // Branch 1: Room idle > 30 days (all partitions dropped -> min_retained = head + 1 = 51)
    assert_eq!(
        classify_room_sync(1, 50, 51, 1, 50),
        proto::SyncDirective::UpToDate
    );
    // Brand new empty room (head = 0, min_retained = 1, local = 0)
    assert_eq!(
        classify_room_sync(1, 0, 1, 1, 0),
        proto::SyncDirective::UpToDate
    );
    // Branch 2: Client caught up right before retained window (local = 50, min_retained = 51, head = 60)
    assert_eq!(
        classify_room_sync(1, 60, 51, 1, 50),
        proto::SyncDirective::DeltaAvailable
    );
    // Branch 3: Client lagged past TTL (local = 49 -> local + 1 = 50 < 51, message 50 expired)
    assert_eq!(
        classify_room_sync(1, 60, 51, 1, 49),
        proto::SyncDirective::SyncGapExpired
    );
    // Branch 4a: Backup restore bumped timeline_epoch (server_epoch = 2 > client_epoch = 1)
    assert_eq!(
        classify_room_sync(2, 50, 51, 1, 50),
        proto::SyncDirective::TimelineEpochReset
    );
    // Branch 4b: Backup restore rolled back head_seq_id below client's local_last_seq
    assert_eq!(
        classify_room_sync(1, 45, 1, 1, 50),
        proto::SyncDirective::TimelineEpochReset
    );
}

#[tokio::test]
async fn sync_watermarks_caps_join_lateral_to_10_hottest_rooms_in_single_query() {
    // Arrange
    let base_ts = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let (conversations, messages, client_rooms, expected_top_10) = build_15_hot_rooms(base_ts);
    let store = Arc::new(MockWatermarkStore {
        conversations,
        messages,
        ..MockWatermarkStore::default()
    });
    let service = WatermarkSyncService::new(
        Arc::clone(&store),
        Arc::new(FixedClock::new(base_ts + Duration::hours(1))),
    );

    // Act
    let resp = service
        .sync_watermarks(
            Uuid::now_v7(),
            &proto::SyncWatermarksRequest {
                rooms: client_rooms,
                last_tombstone_id: 0,
                inline_delta_threshold: 20,
                last_edit_cursor_ms: 0,
            },
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(store.lateral_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        *store.last_lateral_target_count.lock().await,
        MAX_INLINE_HOT_ROOMS
    );
    assert_eq!(*store.last_lateral_target_ids.lock().await, expected_top_10);
    assert_eq!(resp.statuses.len(), 15);
    let inlined = resp
        .statuses
        .iter()
        .filter(|s| !s.inline_messages.is_empty())
        .count();
    let deferred = resp
        .statuses
        .iter()
        .filter(|s| s.inline_messages.is_empty() && s.has_more_delta)
        .count();
    assert_eq!(inlined, 10);
    assert_eq!(deferred, 5);
}

fn build_lookback_store(
    now: DateTime<Utc>,
    conv_kept: Uuid,
    conv_discovered: Uuid,
) -> Arc<MockWatermarkStore> {
    Arc::new(MockWatermarkStore {
        conversations: vec![
            make_conv_state(conv_kept, 20, 21, now - Duration::days(35), 20),
            make_conv_state(conv_discovered, 3, 1, now, 0),
        ],
        messages: vec![
            make_message_row(
                conv_kept,
                1,
                18,
                now - Duration::hours(2),
                Some(now - Duration::seconds(4)),
            ),
            make_message_row(
                conv_kept,
                1,
                17,
                now - Duration::hours(3),
                Some(now - Duration::seconds(10)),
            ),
        ],
        tombstones: vec![
            make_tombstone_row(40, conv_kept, 10, now - Duration::minutes(5)),
            make_tombstone_row(45, conv_kept, 12, now - Duration::seconds(2)),
        ],
        ..MockWatermarkStore::default()
    })
}

#[tokio::test]
async fn sync_watermarks_returns_edit_lookback_5s_tombstones_discovered_and_removed_rooms() {
    // Arrange
    let now = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 10).unwrap();
    let cursor_ms = now.timestamp_millis();
    let (conv_kept, conv_discovered, conv_removed) =
        (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    let store = build_lookback_store(now, conv_kept, conv_discovered);
    let service = WatermarkSyncService::new(Arc::clone(&store), Arc::new(FixedClock::new(now)));

    // Act
    let resp = service
        .sync_watermarks(
            Uuid::now_v7(),
            &proto::SyncWatermarksRequest {
                rooms: vec![
                    room_watermark(conv_kept, 20),
                    room_watermark(conv_removed, 9),
                ],
                last_tombstone_id: 40,
                inline_delta_threshold: 20,
                last_edit_cursor_ms: cursor_ms,
            },
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(resp.statuses.len(), 1);
    assert_eq!(
        resp.statuses[0].directive,
        proto::SyncDirective::UpToDate as i32
    );
    assert_eq!(
        resp.discovered_conversation_ids,
        vec![conv_discovered.to_string()]
    );
    assert_eq!(
        resp.removed_conversation_ids,
        vec![conv_removed.to_string()]
    );
    assert_eq!(resp.tombstones.len(), 1);
    assert_eq!(resp.tombstones[0].tombstone_id, 45);
    assert_eq!(resp.server_tombstone_id, 45);
    assert_eq!(
        *store.last_edit_since_ms.lock().await,
        Some(cursor_ms - EDIT_CURSOR_LOOKBACK_MS)
    );
    assert_eq!(resp.edited_messages.len(), 1);
    assert_eq!(resp.edited_messages[0].seq_id, 18);
    assert!(resp.server_edit_cursor_ms >= cursor_ms);
}

#[tokio::test]
async fn sync_watermarks_rejects_requests_exceeding_500_rooms() {
    // Arrange
    let store = Arc::new(MockWatermarkStore::default());
    let service = WatermarkSyncService::new(
        store,
        Arc::new(FixedClock::new(
            Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap(),
        )),
    );
    let rooms = (0..=MAX_WATERMARK_ROOMS)
        .map(|i| room_watermark(Uuid::from_u128(u128::try_from(i + 1).unwrap()), 0))
        .collect();

    // Act
    let err = service
        .sync_watermarks(
            Uuid::now_v7(),
            &proto::SyncWatermarksRequest {
                rooms,
                last_tombstone_id: 0,
                inline_delta_threshold: 20,
                last_edit_cursor_ms: 0,
            },
        )
        .await
        .unwrap_err();

    // Assert
    assert!(matches!(err, AppError::InvalidInput { .. }));
}

#[tokio::test]
async fn batch_read_ack_sorts_by_conversation_id_asc_and_merges_duplicates() {
    // Arrange: unsorted conversation IDs with duplicate room having older & newer cursors
    let (id_c, id_a, id_b) = (
        Uuid::from_u128(300),
        Uuid::from_u128(100),
        Uuid::from_u128(200),
    );
    let store = Arc::new(MockWatermarkStore::default());
    let service = WatermarkSyncService::new(
        Arc::clone(&store),
        Arc::new(FixedClock::new(
            Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap(),
        )),
    );
    let req = proto::BatchReadAck {
        cursors: vec![
            proto::ReadCursor {
                conversation_id: id_c.to_string(),
                timeline_epoch: 1,
                last_read_seq_id: 10,
            },
            proto::ReadCursor {
                conversation_id: id_a.to_string(),
                timeline_epoch: 1,
                last_read_seq_id: 5,
            },
            proto::ReadCursor {
                conversation_id: id_b.to_string(),
                timeline_epoch: 1,
                last_read_seq_id: 7,
            },
            proto::ReadCursor {
                conversation_id: id_a.to_string(),
                timeline_epoch: 2,
                last_read_seq_id: 2, // Higher epoch supersedes (1, 5)
            },
        ],
    };

    // Act
    let updated = service.batch_read_ack(Uuid::now_v7(), &req).await.unwrap();
    let applied = store.recorded_read_acks.lock().await.clone();

    // Assert: strictly sorted `id_a < id_b < id_c` to prevent AB/BA cross-room deadlocks
    assert_eq!(updated, 3);
    assert_eq!(applied.len(), 3);
    assert_eq!(applied[0].conversation_id, id_a);
    assert_eq!(applied[0].timeline_epoch, 2);
    assert_eq!(applied[0].last_read_seq_id, 2);
    assert_eq!(applied[1].conversation_id, id_b);
    assert_eq!(applied[2].conversation_id, id_c);
    assert!(
        applied
            .windows(2)
            .all(|w| w[0].conversation_id < w[1].conversation_id)
    );
}

#[tokio::test]
async fn fetch_delta_range_enforces_200_page_cap_and_membership_rbac() {
    // Arrange: 205 messages in a conversation
    let now = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let conv_id = Uuid::from_u128(500);
    let outsider_conv = Uuid::from_u128(999);
    let messages = (1..=205_i64)
        .map(|seq| make_message_row(conv_id, 1, seq, now, None))
        .collect();
    let store = Arc::new(MockWatermarkStore {
        conversations: vec![make_conv_state(conv_id, 205, 1, now, 0)],
        messages,
        ..MockWatermarkStore::default()
    });
    let service = WatermarkSyncService::new(store, Arc::new(FixedClock::new(now)));

    // Act: request limit=500 (must clamp to 200) and test non-member rejection
    let page_1 = service
        .fetch_delta_range(Uuid::now_v7(), &delta_req(conv_id, 1, 500))
        .await
        .unwrap();
    let page_2 = service
        .fetch_delta_range(
            Uuid::now_v7(),
            &delta_req(conv_id, page_1.next_from_seq, 200),
        )
        .await
        .unwrap();
    let forbidden = service
        .fetch_delta_range(Uuid::now_v7(), &delta_req(outsider_conv, 1, 50))
        .await
        .unwrap_err();

    // Assert
    assert_eq!(page_1.messages.len(), MAX_DELTA_PAGE_LIMIT as usize);
    assert!(page_1.has_more);
    assert_eq!(page_1.next_from_seq, 201);
    assert_eq!(page_2.messages.len(), 5);
    assert!(!page_2.has_more);
    assert_eq!(page_2.next_from_seq, 206);
    assert!(matches!(forbidden, AppError::Forbidden));
}

#[test]
fn helpers_and_sql_contracts_match_design_spec() {
    assert_eq!(compute_edit_lookback_ms(10_000), 5_000);
    assert_eq!(compute_edit_lookback_ms(4_999), 0);
    assert_eq!(compute_edit_lookback_ms(0), 0);
    assert_eq!(normalize_delta_limit(0), 100);
    assert_eq!(normalize_delta_limit(999), 200);
    assert!(prepare_sorted_read_cursors(&[]).unwrap().is_empty());
    assert!(SQL_FETCH_INLINE_MESSAGES_LATERAL.contains("JOIN LATERAL"));
    assert!(SQL_FETCH_TOMBSTONES_SINCE.contains("AND id > $2"));
    assert!(SQL_FETCH_EDITED_MESSAGES_SINCE.contains("edited_at IS NOT NULL"));
    assert!(SQL_UPDATE_MEMBER_READ_CURSOR.contains("last_read_epoch < $3"));
}

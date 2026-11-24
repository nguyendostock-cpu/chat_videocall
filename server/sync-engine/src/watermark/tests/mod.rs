//! Unit tests for batched watermark sync, `BatchReadAck`, and `FetchDeltaRange`.

mod fixtures;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use chrono::{Duration, TimeZone, Utc};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::AppError;
use chat_proto::v1 as proto;

use super::{
    EDIT_CURSOR_LOOKBACK_MS, MAX_DELTA_PAGE_LIMIT, MAX_INLINE_HOT_ROOMS, MAX_WATERMARK_ROOMS,
    SQL_FETCH_DELTA_RANGE, SQL_FETCH_EDITED_MESSAGES_SINCE, SQL_FETCH_INLINE_MESSAGES_LATERAL,
    SQL_FETCH_TOMBSTONES_SINCE, SQL_UPDATE_MEMBER_READ_CURSOR, WatermarkSyncService,
    classify_room_sync, compute_edit_lookback_ms, normalize_delta_limit,
    prepare_sorted_read_cursors, stored_row_to_proto_message,
};
use fixtures::{
    MockWatermarkStore, build_15_hot_rooms, build_lookback_store, delta_req, make_conv_state,
    make_message_row, room_watermark,
};

#[test]
fn classify_room_sync_proves_all_four_min_retained_seq_branches_zero_false_alarms() {
    // Arrange / Act / Assert: Branch 1 — Room idle > 30 days (min_retained = head + 1 = 51)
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
fn domain_bounds_and_sql_contracts_match_design_spec() {
    // Arrange / Act / Assert
    assert_eq!(compute_edit_lookback_ms(10_000), 5_000);
    assert_eq!(compute_edit_lookback_ms(4_999), 0);
    assert_eq!(compute_edit_lookback_ms(0), 0);
    assert_eq!(normalize_delta_limit(0), 100);
    assert_eq!(normalize_delta_limit(999), 200);
    assert!(prepare_sorted_read_cursors(&[]).unwrap().is_empty());
    assert!(SQL_FETCH_INLINE_MESSAGES_LATERAL.contains("JOIN LATERAL"));
    assert!(SQL_FETCH_INLINE_MESSAGES_LATERAL.contains("m.e2ee_ciphertext"));
    assert!(SQL_FETCH_INLINE_MESSAGES_LATERAL.contains("msg.e2ee_ciphertext"));
    assert!(SQL_FETCH_TOMBSTONES_SINCE.contains("AND id > $2"));
    assert!(SQL_FETCH_EDITED_MESSAGES_SINCE.contains("edited_at IS NOT NULL"));
    assert!(SQL_FETCH_EDITED_MESSAGES_SINCE.contains("m.e2ee_ciphertext"));
    assert!(SQL_FETCH_DELTA_RANGE.contains("m.e2ee_ciphertext"));
    assert!(SQL_UPDATE_MEMBER_READ_CURSOR.contains("last_read_epoch < $3"));
}

#[test]
fn stored_row_mapper_preserves_e2ee_ciphertext_and_clears_when_revoked() {
    let now = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let mut row = make_message_row(Uuid::now_v7(), 1, 7, now, None);
    row.body_text = None;
    row.e2ee_ciphertext = Some(vec![0xDE, 0xAD, 0xBE, 0xEF]);

    let active = stored_row_to_proto_message(&row).unwrap();
    assert!(active.body_text.is_empty());
    assert_eq!(active.e2ee_ciphertext, vec![0xDE, 0xAD, 0xBE, 0xEF]);

    row.revoked_at = Some(now + Duration::seconds(5));
    let revoked = stored_row_to_proto_message(&row).unwrap();
    assert!(revoked.e2ee_ciphertext.is_empty());
}

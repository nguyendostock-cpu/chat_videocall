//! Live `PostgreSQL` 18.7 integration tests for `chat-sync-engine`: cross-midnight `00:00 UTC`
//! idempotency across daily partitions and backup restore `timeline_epoch` bump (`WP-11` Pillar 3).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::print_stdout
)]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{NaiveDate, TimeZone, Utc};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::sync::OnceCell;
use tokio::task::JoinSet;
use uuid::Uuid;

use chat_common::clock::{Clock, FixedClock};
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_sync_engine::seq_allocator::{
    AllocateMessageInput, MessageKind, PgSeqStore, SeqAllocator,
};
use chat_sync_engine::ttl_gc::{PgTtlGcStore, TtlGcStore};
use chat_sync_engine::watermark::WatermarkSyncService;

static MIGRATE_ONCE: OnceCell<()> = OnceCell::const_new();

fn require_live_db() -> bool {
    std::env::var("TEST_REQUIRE_LIVE_DB")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

async fn connect_pg18() -> Option<PgPool> {
    connect_pg18_with_max_connections(8).await
}

async fn connect_pg18_with_max_connections(max_connections: u32) -> Option<PgPool> {
    let Some(url) = std::env::var("TEST_DATABASE_URL")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .ok()
        .filter(|s| !s.trim().is_empty())
    else {
        assert!(
            !require_live_db(),
            "DATABASE_URL required when TEST_REQUIRE_LIVE_DB=1"
        );
        return None;
    };
    let pool = match PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&url)
        .await
    {
        Ok(p) => p,
        Err(err) => {
            assert!(!require_live_db(), "PostgreSQL 18 unreachable: {err}");
            return None;
        }
    };
    MIGRATE_ONCE
        .get_or_init(|| async {
            sqlx::migrate!("../migrations")
                .run(&pool)
                .await
                .expect("run migrations");
        })
        .await;
    Some(pool)
}

async fn seed_user_and_group(pool: &PgPool, tag: &str) -> (Uuid, Uuid) {
    let user_id = Uuid::now_v7();
    let conv_id = Uuid::now_v7();
    let suffix = &user_id.simple().to_string()[20..];
    sqlx::query(
        "INSERT INTO users (id, username, email, password_hash, display_name) \
         VALUES ($1, $2, $3, 'argon2-test', $4)",
    )
    .bind(user_id)
    .bind(format!("se_{tag}_{suffix}"))
    .bind(format!("se_{tag}_{suffix}@example.test"))
    .bind(format!("Sync {tag}"))
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO conversations (id, conv_type, title, created_by) \
         VALUES ($1, 'GROUP', $2, $3)",
    )
    .bind(conv_id)
    .bind(format!("Room {tag}"))
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO conversation_members (conversation_id, user_id, role, last_read_seq_id) \
         VALUES ($1, $2, 'OWNER', 0)",
    )
    .bind(conv_id)
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();

    (user_id, conv_id)
}

fn text_input(
    conv_id: Uuid,
    sender_id: Uuid,
    client_msg_id: Uuid,
    text: &str,
) -> AllocateMessageInput {
    AllocateMessageInput {
        conversation_id: conv_id,
        sender_id,
        client_msg_id,
        msg_type: MessageKind::Text,
        body_text: Some(text.to_owned()),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
    }
}

#[tokio::test]
async fn cross_midnight_utc_idempotency_allocates_once_across_daily_partitions() {
    // Arrange: Day 1 = 2025-06-14T23:59:59.950Z, Day 2 = 2025-06-15T00:00:00.250Z
    let Some(pool) = connect_pg18().await else {
        return;
    };
    let gc_store = PgTtlGcStore::new(pool.clone());
    gc_store
        .ensure_daily_message_partition(NaiveDate::from_ymd_opt(2025, 6, 14).unwrap())
        .await
        .unwrap();
    gc_store
        .ensure_daily_message_partition(NaiveDate::from_ymd_opt(2025, 6, 15).unwrap())
        .await
        .unwrap();

    let (user_id, conv_id) = seed_user_and_group(&pool, "mid").await;
    let before_midnight = Utc.with_ymd_and_hms(2025, 6, 14, 23, 59, 59).unwrap()
        + chrono::Duration::milliseconds(950);
    let after_midnight =
        Utc.with_ymd_and_hms(2025, 6, 15, 0, 0, 0).unwrap() + chrono::Duration::milliseconds(250);
    let clock = Arc::new(FixedClock::new(before_midnight));
    let allocator = Arc::new(SeqAllocator::new(
        PgSeqStore::new(pool.clone()),
        Arc::clone(&clock) as Arc<dyn Clock>,
    ));
    let input = text_input(
        conv_id,
        user_id,
        Uuid::now_v7(),
        "Tin nhắn xuyên nửa đêm UTC",
    );

    // Act 1: Initial send at 23:59:59.950Z -> lands in messages_2025_06_14
    let first = allocator.allocate_message(&input).await.unwrap();
    assert!(!first.is_duplicate);
    assert_eq!(first.seq_id, 1);

    // Act 2: Advance across 00:00:00 UTC and fire 5 concurrent retries
    clock.set(after_midnight);
    let mut retries = JoinSet::new();
    for _ in 0..5 {
        let alloc_cl = Arc::clone(&allocator);
        let in_cl = input.clone();
        retries.spawn(async move { alloc_cl.allocate_message(&in_cl).await.unwrap() });
    }

    // Assert: 0 duplicate rows created across daily partition boundary
    while let Some(res) = retries.join_next().await {
        let out = res.unwrap();
        assert!(out.is_duplicate);
        assert_eq!(out.server_msg_id, first.server_msg_id);
        assert_eq!(out.seq_id, 1);
    }
    let (msg_count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM messages WHERE conversation_id = $1")
            .bind(conv_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(msg_count, 1);
}

#[tokio::test]
async fn epoch_bump_after_backup_restore_triggers_timeline_epoch_reset_directive() {
    // Arrange: Simulate `restore-with-epoch-bump.sh` SQL on an isolated conversation
    let Some(pool) = connect_pg18().await else {
        return;
    };
    let (user_id, conv_id) = seed_user_and_group(&pool, "epb").await;
    sqlx::query(
        "UPDATE conversations \
         SET head_seq_id = 10, timeline_epoch = timeline_epoch + 1, \
             min_retained_seq_id = 11, updated_at = NOW() \
         WHERE id = $1",
    )
    .bind(conv_id)
    .execute(&pool)
    .await
    .unwrap();

    // Act: Client reconnects holding pre-crash state (client_epoch = 1, local_last_seq = 25 > 10)
    let wm_svc = WatermarkSyncService::from_pool(pool);
    let resp = wm_svc
        .sync_watermarks(
            user_id,
            &proto::SyncWatermarksRequest {
                rooms: vec![proto::RoomWatermark {
                    conversation_id: conv_id.to_string(),
                    client_epoch: 1,
                    local_last_seq: 25,
                }],
                last_tombstone_id: 0,
                inline_delta_threshold: 20,
                last_edit_cursor_ms: 0,
            },
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(resp.statuses.len(), 1);
    assert_eq!(
        resp.statuses[0].directive,
        proto::SyncDirective::TimelineEpochReset as i32
    );
    assert_eq!(resp.statuses[0].server_epoch, 2);
    assert_eq!(resp.statuses[0].server_head_seq, 10);
}

#[derive(Clone, Copy)]
struct AllocOutcome {
    server_msg_id: Uuid,
    seq_id: u64,
    is_duplicate: bool,
}

fn build_concurrent_payloads(rooms: &[(Uuid, Uuid)]) -> Vec<AllocateMessageInput> {
    let mut payloads = Vec::with_capacity(240);
    for &(user_id, conv_id) in rooms {
        for msg_idx in 0..50_usize {
            let input = text_input(conv_id, user_id, Uuid::now_v7(), &format!("msg-{msg_idx}"));
            if msg_idx < 10 {
                payloads.push(input.clone());
            }
            payloads.push(input);
        }
    }
    payloads
}

fn verify_idempotency_and_collect_seqs(
    by_key: HashMap<(Uuid, Uuid), Vec<AllocOutcome>>,
) -> HashMap<Uuid, Vec<u64>> {
    assert_eq!(by_key.len(), 200);
    let mut seqs_per_room: HashMap<Uuid, Vec<u64>> = HashMap::new();
    for ((conv_id, _client_id), outcomes) in by_key {
        let first = outcomes[0];
        let non_dup_count = outcomes
            .iter()
            .filter(|o| {
                assert_eq!(o.server_msg_id, first.server_msg_id);
                assert_eq!(o.seq_id, first.seq_id);
                !o.is_duplicate
            })
            .count();
        assert_eq!(non_dup_count, 1);
        seqs_per_room.entry(conv_id).or_default().push(first.seq_id);
    }
    seqs_per_room
}

async fn assert_room_db_state(pool: &PgPool, user_id: Uuid, conv_id: Uuid, mut seqs: Vec<u64>) {
    seqs.sort_unstable();
    assert_eq!(seqs, (1_u64..=50).collect::<Vec<_>>());
    let (head_seq,): (i64,) = sqlx::query_as("SELECT head_seq_id FROM conversations WHERE id = $1")
        .bind(conv_id)
        .fetch_one(pool)
        .await
        .unwrap();
    let (msg_count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM messages WHERE conversation_id = $1")
            .bind(conv_id)
            .fetch_one(pool)
            .await
            .unwrap();
    let (last_read_seq,): (i64,) = sqlx::query_as(
        "SELECT last_read_seq_id FROM conversation_members \
         WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(conv_id)
    .bind(user_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!((head_seq, msg_count, last_read_seq), (50, 50, 50));
}

#[tokio::test]
async fn concurrent_batch_allocation_200_msgs_and_retries_across_4_rooms_on_pg_pool_20() {
    // Arrange: PgPool(20), 4 rooms, 50 unique messages + 10 concurrent retries per room (240 total)
    let Some(pool) = connect_pg18_with_max_connections(20).await else {
        return;
    };
    let now = Utc.with_ymd_and_hms(2025, 6, 16, 12, 0, 0).unwrap();
    PgTtlGcStore::new(pool.clone())
        .ensure_daily_message_partition(NaiveDate::from_ymd_opt(2025, 6, 16).unwrap())
        .await
        .unwrap();

    let mut rooms = Vec::with_capacity(4);
    for idx in 0..4 {
        rooms.push(seed_user_and_group(&pool, &format!("b{idx}")).await);
    }
    let allocator = Arc::new(SeqAllocator::new(
        PgSeqStore::new(pool.clone()),
        Arc::new(FixedClock::new(now)) as Arc<dyn Clock>,
    ));
    assert!(allocator.advances_sender_read_cursor_on_write());

    // Act: Fire all 240 valid allocations + 1 missing conversation concurrently
    let missing_fut = {
        let alloc = Arc::clone(&allocator);
        let sender = rooms[0].0;
        tokio::spawn(async move {
            alloc
                .allocate_message(&text_input(Uuid::now_v7(), sender, Uuid::now_v7(), "ghost"))
                .await
        })
    };
    let mut tasks = JoinSet::new();
    for input in build_concurrent_payloads(&rooms) {
        let alloc = Arc::clone(&allocator);
        tasks.spawn(async move { alloc.allocate_message(&input).await });
    }

    let mut by_key: HashMap<(Uuid, Uuid), Vec<AllocOutcome>> = HashMap::new();
    while let Some(res) = tasks.join_next().await {
        let allocated = res
            .unwrap()
            .expect("zero errors under 240 concurrent writes");
        by_key
            .entry((allocated.conversation_id, allocated.client_msg_id))
            .or_default()
            .push(AllocOutcome {
                server_msg_id: allocated.server_msg_id,
                seq_id: allocated.seq_id,
                is_duplicate: allocated.is_duplicate,
            });
    }
    assert!(matches!(
        missing_fut.await.unwrap(),
        Err(AppError::NotFound)
    ));

    // Assert: 200 unique messages, exact idempotency on retries, gap-free seq 1..=50 & cursor = 50
    let mut seqs_per_room = verify_idempotency_and_collect_seqs(by_key);
    for &(user_id, conv_id) in &rooms {
        let seqs = seqs_per_room.remove(&conv_id).unwrap();
        assert_room_db_state(&pool, user_id, conv_id, seqs).await;
    }
}

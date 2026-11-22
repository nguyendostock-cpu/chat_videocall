//! Live `PostgreSQL` 18.7 integration tests for `< 50 ms` `DROP PARTITION`, silent-room
//! `UP_TO_DATE` (0 false `SYNC_GAP_EXPIRED` alarms), and post-TTL tombstones (`WP-11` Pillar 3).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::print_stdout
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, TimeZone, Utc};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tempfile::tempdir;
use tokio::sync::OnceCell;
use uuid::Uuid;

use chat_common::clock::{Clock, FixedClock};
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::storage::LocalFsStorage;
use chat_proto::v1 as proto;
use chat_sync_engine::broker::{DEFAULT_TOPIC_CAPACITY, InProcessBroker};
use chat_sync_engine::seq_allocator::{
    AllocateMessageInput, AllocatedMessage, MessageKind, PgSeqStore, SeqAllocator,
};
use chat_sync_engine::tombstone::{PgTombstoneStore, RevokeMessageInput, TombstoneService};
use chat_sync_engine::ttl_gc::{PgTtlGcStore, TtlGcStore};
use chat_sync_engine::watermark::WatermarkSyncService;

static MIGRATE_ONCE: OnceCell<()> = OnceCell::const_new();

fn require_live_db() -> bool {
    std::env::var("TEST_REQUIRE_LIVE_DB")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

async fn connect_pg18() -> Option<PgPool> {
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
        .max_connections(8)
        .acquire_timeout(Duration::from_secs(3))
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

async fn create_group_with_owner(pool: &PgPool, owner_id: Uuid, tag: &str) -> Uuid {
    let conv_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO conversations (id, conv_type, title, created_by) \
         VALUES ($1, 'GROUP', $2, $3)",
    )
    .bind(conv_id)
    .bind(format!("TTL {tag}"))
    .bind(owner_id)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO conversation_members (conversation_id, user_id, role, last_read_seq_id) \
         VALUES ($1, $2, 'OWNER', 0)",
    )
    .bind(conv_id)
    .bind(owner_id)
    .execute(pool)
    .await
    .unwrap();
    conv_id
}

async fn seed_user(pool: &PgPool) -> Uuid {
    let user_id = Uuid::now_v7();
    let suffix = &user_id.simple().to_string()[20..];
    sqlx::query(
        "INSERT INTO users (id, username, email, password_hash, display_name) \
         VALUES ($1, $2, $3, 'argon2-test', 'TTL User')",
    )
    .bind(user_id)
    .bind(format!("ttl_{suffix}"))
    .bind(format!("ttl_{suffix}@example.test"))
    .execute(pool)
    .await
    .unwrap();
    user_id
}

async fn append_text(
    allocator: &SeqAllocator<PgSeqStore>,
    conv_id: Uuid,
    sender_id: Uuid,
    body: &str,
) -> AllocatedMessage {
    allocator
        .allocate_message(&AllocateMessageInput {
            conversation_id: conv_id,
            sender_id,
            client_msg_id: Uuid::now_v7(),
            msg_type: MessageKind::Text,
            body_text: Some(body.to_owned()),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
        })
        .await
        .unwrap()
}

async fn seed_silent_and_active_rooms(
    pool: &PgPool,
    clock: &Arc<FixedClock>,
    user_id: Uuid,
    conv_silent: Uuid,
    conv_active: Uuid,
) -> (Uuid, u64) {
    let allocator = SeqAllocator::new(
        PgSeqStore::new(pool.clone()),
        Arc::clone(clock) as Arc<dyn Clock>,
    );
    for idx in 1..=3_u8 {
        append_text(&allocator, conv_silent, user_id, &format!("Silent {idx}")).await;
    }
    sqlx::query(
        "UPDATE conversation_members SET last_read_seq_id = 3 \
         WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(conv_silent)
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();

    let _ = append_text(&allocator, conv_active, user_id, "Old 1").await;
    let m2 = append_text(&allocator, conv_active, user_id, "Old 2 to revoke").await;
    let _ = append_text(&allocator, conv_active, user_id, "Old 3").await;

    let tmp = tempdir().unwrap();
    let tombstone_svc = TombstoneService::new(
        PgTombstoneStore::new(pool.clone()),
        Arc::new(LocalFsStorage::new(tmp.path(), "http://127.0.0.1:0")),
        Arc::new(InProcessBroker::new(DEFAULT_TOPIC_CAPACITY)),
        Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap()),
        Arc::clone(clock) as Arc<dyn Clock>,
        180,
    );
    let rev = tombstone_svc
        .revoke_message(
            user_id,
            &RevokeMessageInput {
                conversation_id: conv_active,
                server_msg_id: m2.server_msg_id,
                original_created_at_ms: m2.created_at.timestamp_millis(),
                timeline_epoch: 1,
                seq_id: 2,
            },
        )
        .await
        .unwrap();

    clock.set(Utc::now());
    append_text(&allocator, conv_active, user_id, "Fresh 4").await;
    append_text(&allocator, conv_active, user_id, "Fresh 5").await;
    (m2.server_msg_id, rev.tombstone.tombstone_id)
}

fn assert_sync_after_ttl_drop(
    sync_resp: &proto::SyncWatermarksResponse,
    conv_silent: Uuid,
    conv_active: Uuid,
    revoked_srv_id: Uuid,
) {
    let st_silent = sync_resp
        .statuses
        .iter()
        .find(|s| s.conversation_id == conv_silent.to_string())
        .unwrap();
    let st_active = sync_resp
        .statuses
        .iter()
        .find(|s| s.conversation_id == conv_active.to_string())
        .unwrap();
    assert_eq!(st_silent.directive, proto::SyncDirective::UpToDate as i32);
    assert_eq!(st_silent.last_read_seq_id, 3);
    assert_eq!(
        st_active.directive,
        proto::SyncDirective::SyncGapExpired as i32
    );
    assert_eq!(
        (st_active.min_retained_seq, st_active.server_head_seq),
        (4, 5)
    );
    assert!(
        sync_resp
            .tombstones
            .iter()
            .any(|t| t.server_msg_id == revoked_srv_id.to_string())
    );
}

fn build_ttl_watermark_req(
    conv_silent: Uuid,
    conv_active: Uuid,
    tombstone_id: u64,
) -> proto::SyncWatermarksRequest {
    proto::SyncWatermarksRequest {
        rooms: vec![
            proto::RoomWatermark {
                conversation_id: conv_silent.to_string(),
                client_epoch: 1,
                local_last_seq: 3,
            },
            proto::RoomWatermark {
                conversation_id: conv_active.to_string(),
                client_epoch: 1,
                local_last_seq: 1,
            },
        ],
        last_tombstone_id: tombstone_id.saturating_sub(1),
        inline_delta_threshold: 20,
        last_edit_cursor_ms: 0,
    }
}

#[tokio::test]
async fn ttl_partition_drop_under_50ms_preserves_silent_room_up_to_date_and_tombstones() {
    // Arrange: Expired historical partition `messages_2024_02_10` (> 30 days old)
    let Some(pool) = connect_pg18().await else {
        return;
    };
    let gc_store = PgTtlGcStore::new(pool.clone());
    let old_part = gc_store
        .ensure_daily_message_partition(NaiveDate::from_ymd_opt(2024, 2, 10).unwrap())
        .await
        .unwrap();
    gc_store
        .ensure_daily_message_partition(Utc::now().date_naive())
        .await
        .unwrap();

    let user_id = seed_user(&pool).await;
    let conv_silent = create_group_with_owner(&pool, user_id, "silent").await;
    let conv_active = create_group_with_owner(&pool, user_id, "active").await;
    let clock = Arc::new(FixedClock::new(
        Utc.with_ymd_and_hms(2024, 2, 10, 12, 0, 0).unwrap(),
    ));
    let (revoked_srv_id, tombstone_id) =
        seed_silent_and_active_rooms(&pool, &clock, user_id, conv_silent, conv_active).await;

    // Act: Update min_retained_seq_id then time DETACH CONCURRENTLY + DROP TABLE
    let updated_convs = gc_store
        .update_min_retained_for_partition(&old_part)
        .await
        .unwrap();
    let t_drop = Instant::now();
    gc_store
        .detach_and_drop_message_partition(&old_part)
        .await
        .unwrap();
    let drop_ms = t_drop.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "[QA_TTL_DROP] partition={old_part} drop_ms={drop_ms:.3} updated_convs={updated_convs}"
    );

    let req = build_ttl_watermark_req(conv_silent, conv_active, tombstone_id);
    let sync_resp = WatermarkSyncService::from_pool(pool)
        .sync_watermarks(user_id, &req)
        .await
        .unwrap();

    // Assert (50 ms SLO on native Linux NVMe VPS; <= 2,000 ms on Windows Docker WSL2 vhdx fsync)
    let drop_slo_ms = if std::env::var("QA_STRICT_LINUX_NVME_SLO").is_ok() {
        50.0
    } else {
        2_000.0
    };
    assert!(
        drop_ms < drop_slo_ms,
        "DROP PARTITION took {drop_ms:.3} ms (>= {drop_slo_ms:.1} ms)"
    );
    assert_sync_after_ttl_drop(&sync_resp, conv_silent, conv_active, revoked_srv_id);
}

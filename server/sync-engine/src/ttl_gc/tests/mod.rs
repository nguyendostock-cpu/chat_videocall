//! Unit tests for `ttl_gc` partition rotation, media eviction, and failure alerting.

mod fixtures;

use std::sync::atomic::Ordering;

use chrono::{NaiveDate, TimeZone, Utc};

use chat_common::storage::ObjectStorage as _;

use super::{
    is_daily_partition_expired, parse_daily_partition_name, sql_create_daily_partition,
    sql_detach_partition_concurrently, sql_drop_partition, sql_update_min_retained_for_partition,
};
use fixtures::{MockGcState, build_gc_fixture, sample_full_cycle_state, seed_media_files};

#[tokio::test]
async fn ttl_gc_precreates_3_future_days_updates_min_retained_before_drop_and_cleans_media() {
    // Arrange: today = 2026-11-21, ttl_days = 14 -> cutoff = 2026-11-07
    let (orphan_main, orphan_thumb) = (
        "msg/2026-11-19/orphan.png",
        "msg/2026-11-19/orphan_thumb.webp",
    );
    let (evict_main, evict_thumb) = ("msg/2026-11-10/old.bin", "msg/2026-11-10/old_thumb.webp");
    let avatar_file = "avatar/user-1/avatar.png";
    let state = sample_full_cycle_state(orphan_main, orphan_thumb, evict_main, evict_thumb);
    let fx = build_gc_fixture(
        state,
        Utc.with_ymd_and_hms(2026, 11, 21, 0, 5, 0).unwrap(),
        vec![78.0, 64.0],
    );
    seed_media_files(
        &fx.storage,
        &[
            (orphan_main, b"orphan"),
            (orphan_thumb, b"thumb"),
            (evict_main, b"old-data"),
            (evict_thumb, b"old-thumb"),
            (avatar_file, b"keep-me"),
        ],
    )
    .await;

    // Act
    let report = fx.runner.run_cycle().await.unwrap();

    // Assert
    assert_eq!(
        report.precreated_message_partitions,
        vec![
            "messages_2026_11_21",
            "messages_2026_11_22",
            "messages_2026_11_23",
            "messages_2026_11_24",
        ]
    );
    assert_eq!(
        report.dropped_message_partitions,
        vec!["messages_2026_11_06"]
    );
    assert_eq!(report.updated_min_retained_conversations, 3);
    assert_eq!(report.dropped_audit_partitions, vec!["audit_logs_2026_04"]);
    assert_eq!(report.deleted_idempotency_rows, 1_250);
    assert_eq!(report.deleted_revoked_device_rows, 42);
    assert_eq!(report.cleaned_orphan_media, 1);
    assert_eq!(report.early_evicted_media, 1);

    let ops = fx.store.state.lock().await.operations_log.clone();
    let idx_update = ops
        .iter()
        .position(|op| op == "update_min_retained:messages_2026_11_06")
        .unwrap();
    let idx_drop = ops
        .iter()
        .position(|op| op == "detach_drop:messages_2026_11_06")
        .unwrap();
    assert!(idx_update < idx_drop);
    for deleted in [orphan_main, orphan_thumb, evict_main, evict_thumb] {
        assert!(fx.storage.head_object(deleted).await.unwrap().is_none());
    }
    assert!(fx.storage.head_object(avatar_file).await.unwrap().is_some());
    assert!(fx.alert_sink.alerts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn ttl_gc_emits_alert_on_two_consecutive_failures_and_resets_on_recovery() {
    // Arrange
    let fx = build_gc_fixture(
        MockGcState::default(),
        Utc.with_ymd_and_hms(2026, 11, 22, 0, 5, 0).unwrap(),
        vec![20.0],
    );
    fx.store.fail_next.store(true, Ordering::SeqCst);

    // Act: fail #1 (no alert), fail #2 (alert!), then recover (counter resets to 0)
    assert!(fx.runner.run_cycle().await.is_err());
    assert_eq!(fx.runner.consecutive_failures(), 1);
    assert!(fx.alert_sink.alerts.lock().unwrap().is_empty());

    assert!(fx.runner.run_cycle().await.is_err());
    assert_eq!(fx.runner.consecutive_failures(), 2);
    assert_eq!(fx.alert_sink.alerts.lock().unwrap().len(), 1);
    assert_eq!(fx.alert_sink.alerts.lock().unwrap()[0].0, 2);

    fx.store.fail_next.store(false, Ordering::SeqCst);
    fx.runner.run_cycle().await.unwrap();

    // Assert
    assert_eq!(fx.runner.consecutive_failures(), 0);
}

#[test]
fn partition_sql_builders_validate_identifiers_and_generate_exact_ddl() {
    // Arrange
    let date = NaiveDate::from_ymd_opt(2026, 11, 6).unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();

    // Act
    let create_sql = sql_create_daily_partition(date).unwrap();
    let min_ret_sql = sql_update_min_retained_for_partition("messages_2026_11_06").unwrap();
    let detach_sql = sql_detach_partition_concurrently("messages", "messages_2026_11_06").unwrap();
    let drop_sql = sql_drop_partition("messages_2026_11_06").unwrap();

    // Assert
    assert_eq!(
        parse_daily_partition_name("messages_2026_11_06"),
        Some(date)
    );
    assert!(is_daily_partition_expired(date, today, 14));
    assert!(!is_daily_partition_expired(
        NaiveDate::from_ymd_opt(2026, 11, 7).unwrap(),
        today,
        14
    ));
    assert!(create_sql.contains("CREATE TABLE IF NOT EXISTS messages_2026_11_06"));
    assert!(create_sql.contains("2026-11-06 00:00:00+00"));
    assert!(create_sql.contains("2026-11-07 00:00:00+00"));
    assert!(min_ret_sql.contains("GREATEST(c.min_retained_seq_id, e.max_seq + 1)"));
    assert_eq!(
        detach_sql,
        "ALTER TABLE messages DETACH PARTITION messages_2026_11_06 CONCURRENTLY"
    );
    assert_eq!(drop_sql, "DROP TABLE IF EXISTS messages_2026_11_06");

    // SQL injection defense: reject arbitrary identifiers
    assert!(
        sql_update_min_retained_for_partition("messages_2026_11_06; DROP TABLE users").is_err()
    );
    assert!(sql_detach_partition_concurrently("messages", "users").is_err());
    assert!(sql_drop_partition("conversations").is_err());
}

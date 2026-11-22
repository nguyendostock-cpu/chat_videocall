use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use tempfile::{TempDir, tempdir};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::error::AppError;
use chat_common::storage::{LocalFsStorage, ObjectStorage as _};

use super::{
    DiskUsageProbe, GcAlertSink, MediaGcCandidate, TtlGcOptions, TtlGcRunner, TtlGcStore,
    daily_partition_name, is_daily_partition_expired, parse_daily_partition_name,
    sql_create_daily_partition, sql_detach_partition_concurrently, sql_drop_partition,
    sql_update_min_retained_for_partition,
};

#[derive(Debug, Default)]
struct MockDiskProbe {
    readings: std::sync::Mutex<Vec<f64>>,
}

impl MockDiskProbe {
    fn sequence(mut values: Vec<f64>) -> Self {
        values.reverse();
        Self {
            readings: std::sync::Mutex::new(values),
        }
    }
}

impl DiskUsageProbe for MockDiskProbe {
    fn media_disk_usage_pct(&self) -> Result<f64, AppError> {
        let mut guard = self.readings.lock().unwrap();
        Ok(guard.pop().unwrap_or(50.0))
    }
}

#[derive(Debug, Default)]
struct RecordingAlertSink {
    alerts: std::sync::Mutex<Vec<(u32, String)>>,
}

impl GcAlertSink for RecordingAlertSink {
    fn notify_consecutive_failure(&self, consecutive_failures: u32, error_code: &str) {
        self.alerts
            .lock()
            .unwrap()
            .push((consecutive_failures, error_code.to_owned()));
    }
}

#[derive(Debug, Default)]
struct MockGcState {
    attached_msg_partitions: Vec<String>,
    attached_audit_partitions: Vec<String>,
    operations_log: Vec<String>,
    orphan_media: Vec<MediaGcCandidate>,
    expired_media: Vec<MediaGcCandidate>,
    eviction_media: Vec<MediaGcCandidate>,
    expired_ids: Vec<Uuid>,
    idempotency_rows_remaining: u64,
    revoked_rows_remaining: u64,
}

#[derive(Debug)]
struct MockGcStore {
    state: Mutex<MockGcState>,
    fail_next: AtomicBool,
    orphan_calls: AtomicUsize,
}

impl MockGcStore {
    fn new(state: MockGcState) -> Self {
        Self {
            state: Mutex::new(state),
            fail_next: AtomicBool::new(false),
            orphan_calls: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl TtlGcStore for Arc<MockGcStore> {
    async fn ensure_daily_message_partition(&self, date: NaiveDate) -> Result<String, AppError> {
        if self.fail_next.load(Ordering::SeqCst) {
            return Err(AppError::Storage(Box::new(std::io::Error::other(
                "simulated db outage",
            ))));
        }
        let name = daily_partition_name(date);
        let mut guard = self.state.lock().await;
        guard.operations_log.push(format!("precreate:{name}"));
        if !guard.attached_msg_partitions.contains(&name) {
            guard.attached_msg_partitions.push(name.clone());
        }
        Ok(name)
    }

    async fn list_daily_message_partitions(&self) -> Result<Vec<String>, AppError> {
        Ok(self.state.lock().await.attached_msg_partitions.clone())
    }

    async fn update_min_retained_for_partition(
        &self,
        partition_name: &str,
    ) -> Result<u64, AppError> {
        let mut guard = self.state.lock().await;
        guard
            .operations_log
            .push(format!("update_min_retained:{partition_name}"));
        Ok(3)
    }

    async fn detach_and_drop_message_partition(
        &self,
        partition_name: &str,
    ) -> Result<(), AppError> {
        let mut guard = self.state.lock().await;
        guard
            .operations_log
            .push(format!("detach_drop:{partition_name}"));
        guard
            .attached_msg_partitions
            .retain(|p| p != partition_name);
        Ok(())
    }

    async fn ensure_monthly_audit_partition(
        &self,
        year: i32,
        month: u32,
    ) -> Result<String, AppError> {
        let name = format!("audit_logs_{year:04}_{month:02}");
        let mut guard = self.state.lock().await;
        if !guard.attached_audit_partitions.contains(&name) {
            guard.attached_audit_partitions.push(name.clone());
        }
        Ok(name)
    }

    async fn list_monthly_audit_partitions(&self) -> Result<Vec<String>, AppError> {
        Ok(self.state.lock().await.attached_audit_partitions.clone())
    }

    async fn detach_and_drop_audit_partition(&self, partition_name: &str) -> Result<(), AppError> {
        let mut guard = self.state.lock().await;
        guard
            .operations_log
            .push(format!("detach_drop_audit:{partition_name}"));
        guard
            .attached_audit_partitions
            .retain(|p| p != partition_name);
        Ok(())
    }

    async fn delete_expired_idempotency_batch(
        &self,
        _now: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        let mut guard = self.state.lock().await;
        let take = guard
            .idempotency_rows_remaining
            .min(u64::try_from(limit).unwrap());
        guard.idempotency_rows_remaining -= take;
        Ok(take)
    }

    async fn delete_expired_revoked_devices_batch(
        &self,
        _cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        let mut guard = self.state.lock().await;
        let take = guard
            .revoked_rows_remaining
            .min(u64::try_from(limit).unwrap());
        guard.revoked_rows_remaining -= take;
        Ok(take)
    }

    async fn delete_expired_password_resets_batch(
        &self,
        _cutoff: DateTime<Utc>,
        _limit: i64,
    ) -> Result<u64, AppError> {
        Ok(0)
    }

    async fn delete_expired_tombstones_batch(
        &self,
        _now: DateTime<Utc>,
        _limit: i64,
    ) -> Result<u64, AppError> {
        Ok(0)
    }

    async fn select_orphan_media_batch(
        &self,
        _created_before: DateTime<Utc>,
        _limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError> {
        self.orphan_calls.fetch_add(1, Ordering::SeqCst);
        let mut guard = self.state.lock().await;
        Ok(std::mem::take(&mut guard.orphan_media))
    }

    async fn select_expired_message_media_batch(
        &self,
        _now: DateTime<Utc>,
        _limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError> {
        let mut guard = self.state.lock().await;
        Ok(std::mem::take(&mut guard.expired_media))
    }

    async fn select_early_eviction_media_batch(
        &self,
        _limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError> {
        let mut guard = self.state.lock().await;
        if guard.eviction_media.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![guard.eviction_media.remove(0)])
    }

    async fn mark_media_expired_batch(
        &self,
        ids: &[Uuid],
        _now: DateTime<Utc>,
    ) -> Result<u64, AppError> {
        let mut guard = self.state.lock().await;
        guard.expired_ids.extend_from_slice(ids);
        Ok(u64::try_from(ids.len()).unwrap())
    }
}

struct GcFixture {
    _dir: TempDir,
    storage: Arc<LocalFsStorage>,
    store: Arc<MockGcStore>,
    alert_sink: Arc<RecordingAlertSink>,
    runner: TtlGcRunner<Arc<MockGcStore>>,
}

fn build_gc_fixture(state: MockGcState, now: DateTime<Utc>, disk_readings: Vec<f64>) -> GcFixture {
    let dir = tempdir().unwrap();
    let storage = Arc::new(LocalFsStorage::new(dir.path(), "https://chat.local"));
    let store = Arc::new(MockGcStore::new(state));
    let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
    let clock = Arc::new(FixedClock::new(now));
    let alert_sink = Arc::new(RecordingAlertSink::default());
    let runner = TtlGcRunner::new(
        Arc::clone(&store),
        Arc::clone(&storage) as Arc<_>,
        config_store,
        clock,
        Arc::new(MockDiskProbe::sequence(disk_readings)),
        Arc::clone(&alert_sink) as Arc<_>,
        TtlGcOptions {
            aux_batch_pause: Duration::ZERO,
            media_batch_pause: Duration::ZERO,
            ..TtlGcOptions::default()
        },
    );
    GcFixture {
        _dir: dir,
        storage,
        store,
        alert_sink,
        runner,
    }
}

async fn seed_media_files(storage: &LocalFsStorage, files: &[(&str, &[u8])]) {
    for &(key, data) in files {
        storage.write_bytes(key, data).await.unwrap();
    }
}

fn sample_full_cycle_state(
    orphan_main: &str,
    orphan_thumb: &str,
    evict_main: &str,
    evict_thumb: &str,
) -> MockGcState {
    MockGcState {
        attached_msg_partitions: vec![
            "messages_2026_11_06".to_owned(),
            "messages_2026_11_07".to_owned(),
        ],
        attached_audit_partitions: vec!["audit_logs_2026_04".to_owned()],
        orphan_media: vec![MediaGcCandidate {
            id: Uuid::now_v7(),
            object_key: orphan_main.to_owned(),
            thumbnail_object_key: Some(orphan_thumb.to_owned()),
        }],
        eviction_media: vec![MediaGcCandidate {
            id: Uuid::now_v7(),
            object_key: evict_main.to_owned(),
            thumbnail_object_key: Some(evict_thumb.to_owned()),
        }],
        idempotency_rows_remaining: 1_250,
        revoked_rows_remaining: 42,
        ..MockGcState::default()
    }
}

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

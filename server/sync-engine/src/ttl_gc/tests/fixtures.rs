//! Mock store, disk probe, alert sink, and fixture builders for `ttl_gc` unit tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use tempfile::{TempDir, tempdir};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::error::AppError;
use chat_common::storage::LocalFsStorage;

use super::super::{
    DiskUsageProbe, GcAlertSink, MediaGcCandidate, TtlGcOptions, TtlGcRunner, TtlGcStore,
    daily_partition_name,
};

#[derive(Debug, Default)]
pub(super) struct MockDiskProbe {
    readings: std::sync::Mutex<Vec<f64>>,
}

impl MockDiskProbe {
    pub(super) fn sequence(mut values: Vec<f64>) -> Self {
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
pub(super) struct RecordingAlertSink {
    pub(super) alerts: std::sync::Mutex<Vec<(u32, String)>>,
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
pub(super) struct MockGcState {
    pub(super) attached_msg_partitions: Vec<String>,
    pub(super) attached_audit_partitions: Vec<String>,
    pub(super) operations_log: Vec<String>,
    pub(super) orphan_media: Vec<MediaGcCandidate>,
    pub(super) expired_media: Vec<MediaGcCandidate>,
    pub(super) eviction_media: Vec<MediaGcCandidate>,
    pub(super) expired_ids: Vec<Uuid>,
    pub(super) idempotency_rows_remaining: u64,
    pub(super) revoked_rows_remaining: u64,
}

#[derive(Debug)]
pub(super) struct MockGcStore {
    pub(super) state: Mutex<MockGcState>,
    pub(super) fail_next: AtomicBool,
    orphan_calls: AtomicUsize,
}

impl MockGcStore {
    pub(super) fn new(state: MockGcState) -> Self {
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

pub(super) struct GcFixture {
    _dir: TempDir,
    pub(super) storage: Arc<LocalFsStorage>,
    pub(super) store: Arc<MockGcStore>,
    pub(super) alert_sink: Arc<RecordingAlertSink>,
    pub(super) runner: TtlGcRunner<Arc<MockGcStore>>,
}

pub(super) fn build_gc_fixture(
    state: MockGcState,
    now: DateTime<Utc>,
    disk_readings: Vec<f64>,
) -> GcFixture {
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

pub(super) async fn seed_media_files(storage: &LocalFsStorage, files: &[(&str, &[u8])]) {
    for &(key, data) in files {
        storage.write_bytes(key, data).await.unwrap();
    }
}

pub(super) fn sample_full_cycle_state(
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

//! Imperative orchestration runner for TTL partition GC, auxiliary cleanup, and media eviction.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use sqlx::PgPool;
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::{Clock, SystemClock};
use chat_common::config::RuntimeConfigStore;
use chat_common::error::AppError;
use chat_common::storage::{ObjectStorage, StorageBackendKind};

use super::domain::{
    AUX_DELETE_BATCH_SIZE, AUX_EXPIRED_GRACE_HOURS, CONSECUTIVE_FAILURE_ALERT_THRESHOLD,
    GcCycleReport, MAX_BATCH_ITERATIONS_PER_CYCLE, MEDIA_GC_BATCH_SIZE, ORPHAN_MEDIA_GRACE_HOURS,
    PRECREATE_FUTURE_MONTHS, TtlGcOptions, add_months, dates_to_precreate,
    is_daily_partition_expired, is_monthly_audit_partition_expired, parse_daily_partition_name,
    parse_monthly_audit_partition_name,
};
use super::repo::{MediaGcCandidate, PgTtlGcStore, TtlGcStore};
use super::{DiskUsageProbe, GcAlertSink, TracingGcAlertSink};

/// Daily Partition TTL GC & Media Cleaner runner with consecutive-failure alerting (`US-038`).
#[derive(Debug)]
pub struct TtlGcRunner<S: TtlGcStore> {
    store: S,
    storage: Arc<dyn ObjectStorage>,
    config_store: Arc<RuntimeConfigStore>,
    clock: Arc<dyn Clock>,
    disk_probe: Arc<dyn DiskUsageProbe>,
    alert_sink: Arc<dyn GcAlertSink>,
    options: TtlGcOptions,
    consecutive_failures: AtomicU32,
}

impl TtlGcRunner<PgTtlGcStore> {
    /// Constructs a production runner wired to `PgPool`, [`SystemClock`], and tracing alerts.
    #[must_use]
    pub fn from_pool(
        pool: PgPool,
        storage: Arc<dyn ObjectStorage>,
        config_store: Arc<RuntimeConfigStore>,
        disk_probe: Arc<dyn DiskUsageProbe>,
    ) -> Self {
        Self::new(
            PgTtlGcStore::new(pool),
            storage,
            config_store,
            Arc::new(SystemClock),
            disk_probe,
            Arc::new(TracingGcAlertSink),
            TtlGcOptions::default(),
        )
    }
}

impl<S: TtlGcStore> TtlGcRunner<S> {
    /// Constructs a runner with injectable store, storage, clock, disk probe, and alert sink.
    #[must_use]
    pub fn new(
        store: S,
        storage: Arc<dyn ObjectStorage>,
        config_store: Arc<RuntimeConfigStore>,
        clock: Arc<dyn Clock>,
        disk_probe: Arc<dyn DiskUsageProbe>,
        alert_sink: Arc<dyn GcAlertSink>,
        options: TtlGcOptions,
    ) -> Self {
        Self {
            store,
            storage,
            config_store,
            clock,
            disk_probe,
            alert_sink,
            options,
            consecutive_failures: AtomicU32::new(0),
        }
    }

    /// Number of consecutive failed GC cycles currently tracked.
    #[must_use]
    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures.load(Ordering::SeqCst)
    }

    /// Executes one full TTL GC cycle and updates consecutive-failure alerting state.
    ///
    /// Emits an alert via [`GcAlertSink`] once `consecutive_failures >= 2` (`US-038`).
    pub async fn run_cycle(&self) -> Result<GcCycleReport, AppError> {
        match self.execute_cycle_inner().await {
            Ok(report) => {
                self.record_cycle_success(&report);
                Ok(report)
            }
            Err(err) => {
                self.record_cycle_failure(&err);
                Err(err)
            }
        }
    }

    fn record_cycle_success(&self, report: &GcCycleReport) {
        self.consecutive_failures.store(0, Ordering::SeqCst);
        metrics::gauge!("ttl_gc_consecutive_failures").set(0.0);
        info!(
            service = "sync-engine",
            precreated_msg_parts = report.precreated_message_partitions.len(),
            dropped_msg_parts = report.dropped_message_partitions.len(),
            orphan_media = report.cleaned_orphan_media,
            expired_media = report.expired_ttl_media,
            early_evicted = report.early_evicted_media,
            "completed TTL GC cycle"
        );
    }

    fn record_cycle_failure(&self, err: &AppError) {
        let failures = self
            .consecutive_failures
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        metrics::gauge!("ttl_gc_consecutive_failures").set(f64::from(failures));
        warn!(
            service = "sync-engine",
            consecutive_failures = failures,
            error_code = err.error_code().as_str(),
            "TTL GC cycle failed"
        );
        if failures >= CONSECUTIVE_FAILURE_ALERT_THRESHOLD {
            self.alert_sink
                .notify_consecutive_failure(failures, err.error_code().as_str());
        }
    }

    async fn execute_cycle_inner(&self) -> Result<GcCycleReport, AppError> {
        let now = self.clock.now_utc();
        let today = now.date_naive();
        let ttl_days = self.config_store.load().server_ttl_days;
        let mut report = GcCycleReport::default();

        self.maintain_message_partitions(today, ttl_days, &mut report)
            .await?;
        self.maintain_audit_partitions(today, &mut report).await?;
        self.cleanup_auxiliary_tables(now, &mut report).await?;
        self.cleanup_media(now, &mut report).await?;

        Ok(report)
    }

    async fn maintain_message_partitions(
        &self,
        today: NaiveDate,
        ttl_days: u16,
        report: &mut GcCycleReport,
    ) -> Result<(), AppError> {
        for date in dates_to_precreate(today) {
            let name = self.store.ensure_daily_message_partition(date).await?;
            report.precreated_message_partitions.push(name);
        }

        let attached = self.store.list_daily_message_partitions().await?;
        for part_name in attached {
            let Some(part_date) = parse_daily_partition_name(&part_name) else {
                continue;
            };
            if !is_daily_partition_expired(part_date, today, ttl_days) {
                continue;
            }
            let updated = self
                .store
                .update_min_retained_for_partition(&part_name)
                .await?;
            report.updated_min_retained_conversations = report
                .updated_min_retained_conversations
                .saturating_add(updated);

            let started = Instant::now();
            self.store
                .detach_and_drop_message_partition(&part_name)
                .await?;
            metrics::histogram!("ttl_partition_drop_duration_ms")
                .record(started.elapsed().as_secs_f64() * 1_000.0);
            report.dropped_message_partitions.push(part_name);
        }
        Ok(())
    }

    async fn maintain_audit_partitions(
        &self,
        today: NaiveDate,
        report: &mut GcCycleReport,
    ) -> Result<(), AppError> {
        for offset in 0..=PRECREATE_FUTURE_MONTHS {
            let (year, month) = add_months(today.year(), today.month(), offset);
            let name = self
                .store
                .ensure_monthly_audit_partition(year, month)
                .await?;
            report.precreated_audit_partitions.push(name);
        }
        let attached = self.store.list_monthly_audit_partitions().await?;
        for part_name in attached {
            let Some(month_start) = parse_monthly_audit_partition_name(&part_name) else {
                continue;
            };
            if is_monthly_audit_partition_expired(
                month_start,
                today,
                self.options.audit_retention_days,
            ) {
                self.store
                    .detach_and_drop_audit_partition(&part_name)
                    .await?;
                report.dropped_audit_partitions.push(part_name);
            }
        }
        Ok(())
    }

    async fn cleanup_auxiliary_tables(
        &self,
        now: DateTime<Utc>,
        report: &mut GcCycleReport,
    ) -> Result<(), AppError> {
        let aux_cutoff = now - chrono::Duration::hours(AUX_EXPIRED_GRACE_HOURS);
        report.deleted_idempotency_rows = self
            .drain_aux_batches(|| {
                self.store
                    .delete_expired_idempotency_batch(now, AUX_DELETE_BATCH_SIZE)
            })
            .await?;
        report.deleted_revoked_device_rows = self
            .drain_aux_batches(|| {
                self.store
                    .delete_expired_revoked_devices_batch(aux_cutoff, AUX_DELETE_BATCH_SIZE)
            })
            .await?;
        report.deleted_password_reset_rows = self
            .drain_aux_batches(|| {
                self.store
                    .delete_expired_password_resets_batch(aux_cutoff, AUX_DELETE_BATCH_SIZE)
            })
            .await?;
        report.deleted_tombstone_rows = self
            .drain_aux_batches(|| {
                self.store
                    .delete_expired_tombstones_batch(now, AUX_DELETE_BATCH_SIZE)
            })
            .await?;
        Ok(())
    }

    async fn drain_aux_batches<F, Fut>(&self, mut delete_once: F) -> Result<u64, AppError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<u64, AppError>>,
    {
        let batch_u64 = u64::try_from(AUX_DELETE_BATCH_SIZE).unwrap_or(1_000);
        let mut total: u64 = 0;
        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let deleted = delete_once().await?;
            total = total.saturating_add(deleted);
            if deleted < batch_u64 {
                break;
            }
            self.pause(self.options.aux_batch_pause).await;
        }
        Ok(total)
    }

    async fn cleanup_media(
        &self,
        now: DateTime<Utc>,
        report: &mut GcCycleReport,
    ) -> Result<(), AppError> {
        report.cleaned_orphan_media = self.cleanup_orphan_media(now).await?;
        report.expired_ttl_media = self.cleanup_expired_ttl_media(now).await?;
        if self.storage.backend_kind() == StorageBackendKind::LocalFs {
            report.early_evicted_media = self.run_early_eviction(now).await?;
        }
        Ok(())
    }

    async fn cleanup_orphan_media(&self, now: DateTime<Utc>) -> Result<u64, AppError> {
        let batch_usize = usize::try_from(MEDIA_GC_BATCH_SIZE).unwrap_or(500);
        let orphan_cutoff = now - chrono::Duration::hours(ORPHAN_MEDIA_GRACE_HOURS);
        let mut total: u64 = 0;
        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let batch = self
                .store
                .select_orphan_media_batch(orphan_cutoff, MEDIA_GC_BATCH_SIZE)
                .await?;
            if batch.is_empty() {
                break;
            }
            total = total.saturating_add(self.delete_and_expire_media(&batch, true, now).await?);
            if batch.len() < batch_usize {
                break;
            }
            self.pause(self.options.media_batch_pause).await;
        }
        Ok(total)
    }

    async fn cleanup_expired_ttl_media(&self, now: DateTime<Utc>) -> Result<u64, AppError> {
        let batch_usize = usize::try_from(MEDIA_GC_BATCH_SIZE).unwrap_or(500);
        // S3/R2 Lifecycle handles physical deletion on `msg/`; LocalFs deletes physically here.
        let delete_physical = self.storage.backend_kind() == StorageBackendKind::LocalFs;
        let mut total: u64 = 0;
        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let batch = self
                .store
                .select_expired_message_media_batch(now, MEDIA_GC_BATCH_SIZE)
                .await?;
            if batch.is_empty() {
                break;
            }
            total = total.saturating_add(
                self.delete_and_expire_media(&batch, delete_physical, now)
                    .await?,
            );
            if batch.len() < batch_usize {
                break;
            }
            self.pause(self.options.media_batch_pause).await;
        }
        Ok(total)
    }

    async fn run_early_eviction(&self, now: DateTime<Utc>) -> Result<u64, AppError> {
        let mut usage_pct = self.disk_probe.media_disk_usage_pct()?;
        metrics::gauge!("media_disk_usage_pct").set(usage_pct);
        if usage_pct <= self.options.early_eviction_high_pct {
            return Ok(0);
        }
        let mut total: u64 = 0;
        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            if usage_pct <= self.options.early_eviction_low_pct {
                break;
            }
            let batch = self
                .store
                .select_early_eviction_media_batch(MEDIA_GC_BATCH_SIZE)
                .await?;
            if batch.is_empty() {
                break;
            }
            let evicted = self.delete_and_expire_media(&batch, true, now).await?;
            total = total.saturating_add(evicted);
            metrics::counter!("early_eviction_total").increment(evicted);
            usage_pct = self.disk_probe.media_disk_usage_pct()?;
            metrics::gauge!("media_disk_usage_pct").set(usage_pct);
            self.pause(self.options.media_batch_pause).await;
        }
        Ok(total)
    }

    async fn delete_and_expire_media(
        &self,
        batch: &[MediaGcCandidate],
        delete_physical: bool,
        now: DateTime<Utc>,
    ) -> Result<u64, AppError> {
        if delete_physical {
            let keys: Vec<String> = batch
                .iter()
                .flat_map(MediaGcCandidate::all_object_keys)
                .collect();
            if !keys.is_empty() {
                self.storage.delete_objects(&keys).await?;
            }
        }
        let ids: Vec<Uuid> = batch.iter().map(|item| item.id).collect();
        self.store.mark_media_expired_batch(&ids, now).await
    }

    async fn pause(&self, duration: Duration) {
        if !duration.is_zero() {
            tokio::time::sleep(duration).await;
        }
    }
}

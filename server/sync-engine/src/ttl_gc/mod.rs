//! Daily partition TTL GC (`DETACH CONCURRENTLY` + `DROP TABLE`), batched auxiliary cleanup,
//! 24h orphan media cleanup, `LocalFsStorage` Early Eviction (> 75% SSD), and consecutive failure
//! alerting (`WP-01`, `US-038`, `ADR-007`).

use std::fmt;

use tracing::error;

use chat_common::error::AppError;

mod disk_probe;
mod domain;
mod media_cleaner;
mod repo;
mod runner;

pub use disk_probe::{DEFAULT_DISK_PROBE_CACHE_TTL, LocalPathDiskUsageProbe};

pub use domain::{
    AUDIT_LOG_RETENTION_DAYS, AUX_DELETE_BATCH_SIZE, AUX_EXPIRED_GRACE_HOURS,
    CONSECUTIVE_FAILURE_ALERT_THRESHOLD, EARLY_EVICTION_HIGH_WATERMARK_PCT,
    EARLY_EVICTION_LOW_WATERMARK_PCT, GcCycleReport, MAX_BATCH_ITERATIONS_PER_CYCLE,
    MEDIA_GC_BATCH_SIZE, ORPHAN_MEDIA_GRACE_HOURS, PRECREATE_FUTURE_DAYS, PRECREATE_FUTURE_MONTHS,
    TtlGcOptions, add_months, daily_partition_name, dates_to_precreate, is_daily_partition_expired,
    monthly_audit_partition_name, parse_daily_partition_name, parse_monthly_audit_partition_name,
    sql_create_daily_partition, sql_create_monthly_audit_partition,
    sql_detach_partition_concurrently, sql_drop_partition, sql_update_min_retained_for_partition,
};
pub use repo::{
    MediaGcCandidate, PgTtlGcStore, SQL_DELETE_EXPIRED_IDEMPOTENCY_BATCH,
    SQL_DELETE_EXPIRED_PASSWORD_RESETS_BATCH, SQL_DELETE_EXPIRED_REVOKED_DEVICES_BATCH,
    SQL_DELETE_EXPIRED_TOMBSTONES_BATCH, SQL_LIST_AUDIT_PARTITIONS, SQL_LIST_MESSAGE_PARTITIONS,
    SQL_MARK_MEDIA_EXPIRED_BATCH, SQL_SELECT_EARLY_EVICTION_MEDIA_BATCH,
    SQL_SELECT_EXPIRED_MESSAGE_MEDIA_BATCH, SQL_SELECT_ORPHAN_MEDIA_BATCH, TtlGcStore,
};
pub use runner::TtlGcRunner;

/// Probe returning current media volume disk utilization percentage (`0.0..=100.0`).
pub trait DiskUsageProbe: Send + Sync + fmt::Debug {
    /// Returns the current disk usage percentage for `LocalFsStorage`.
    fn media_disk_usage_pct(&self) -> Result<f64, AppError>;
}

/// No-op disk probe used when `S3PresignedStorage` is configured (no local SSD media pool).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopDiskUsageProbe;

impl DiskUsageProbe for NoopDiskUsageProbe {
    fn media_disk_usage_pct(&self) -> Result<f64, AppError> {
        Ok(0.0)
    }
}

/// Optional alert sink invoked whenever TTL GC fails `>= 2` consecutive cycles (`US-038`).
pub trait GcAlertSink: Send + Sync + fmt::Debug {
    /// Emits a Sev-2 operational alert for consecutive TTL GC failures.
    fn notify_consecutive_failure(&self, consecutive_failures: u32, error_code: &str);
}

/// Default alert sink logging structured Zero-PII `ERROR` + incrementing `ttl_gc_alerts_total`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TracingGcAlertSink;

impl GcAlertSink for TracingGcAlertSink {
    fn notify_consecutive_failure(&self, consecutive_failures: u32, error_code: &str) {
        metrics::counter!("ttl_gc_alerts_total").increment(1);
        error!(
            service = "sync-engine",
            alert = "TTL_GC_CONSECUTIVE_FAILURE",
            consecutive_failures,
            error_code,
            "TTL GC failed consecutively; operator intervention required"
        );
    }
}

#[cfg(test)]
mod tests;

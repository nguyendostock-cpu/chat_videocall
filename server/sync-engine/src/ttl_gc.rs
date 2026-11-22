//! Daily partition TTL GC (`DETACH CONCURRENTLY` + `DROP TABLE`), batched auxiliary cleanup,
//! 24h orphan media cleanup, `LocalFsStorage` Early Eviction (> 75% SSD), and consecutive failure
//! alerting (`WP-01`, `US-038`, `ADR-007`).

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chat_common::clock::{Clock, SystemClock};
use chat_common::config::RuntimeConfigStore;
use chat_common::error::AppError;
use chat_common::storage::{ObjectStorage, StorageBackendKind};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use tracing::{error, info, warn};
use uuid::Uuid;

/// Number of future days to pre-create `messages_YYYY_MM_DD` partitions (`today ..= today + 3`).
pub const PRECREATE_FUTURE_DAYS: i64 = 3;
/// Number of future months to pre-create `audit_logs_YYYY_MM` partitions.
pub const PRECREATE_FUTURE_MONTHS: u32 = 2;
/// Default retention window for monthly `audit_logs_YYYY_MM` partitions (180 days).
pub const AUDIT_LOG_RETENTION_DAYS: i64 = 180;
/// Grace period before deleting abandoned `status = 'UPLOADING'` media objects (24 hours).
pub const ORPHAN_MEDIA_GRACE_HOURS: i64 = 24;
/// Grace period after expiry before purging `revoked_device_events` & `password_reset_tokens` (1h).
pub const AUX_EXPIRED_GRACE_HOURS: i64 = 1;
/// Batch size for auxiliary table deletes (`message_idempotency`, `revoked_device_events`, etc.).
pub const AUX_DELETE_BATCH_SIZE: i64 = 1_000;
/// Batch size for media object cleanup & Early Eviction.
pub const MEDIA_GC_BATCH_SIZE: i64 = 500;
/// Disk usage percentage that triggers Early Eviction on `LocalFsStorage` (`database-design.md` §1.5).
pub const EARLY_EVICTION_HIGH_WATERMARK_PCT: f64 = 75.0;
/// Target disk usage percentage at which Early Eviction stops (`database-design.md` §1.5).
pub const EARLY_EVICTION_LOW_WATERMARK_PCT: f64 = 65.0;
/// Consecutive failure count threshold that triggers an operational alert (`US-038`).
pub const CONSECUTIVE_FAILURE_ALERT_THRESHOLD: u32 = 2;
/// Safety upper bound on loop iterations per GC cycle to prevent unbounded runtime.
pub const MAX_BATCH_ITERATIONS_PER_CYCLE: usize = 200;

/// SQL: List all currently attached child partitions of `messages`.
pub const SQL_LIST_MESSAGE_PARTITIONS: &str = "\
SELECT c.relname::TEXT \
FROM pg_inherits i \
INNER JOIN pg_class c ON c.oid = i.inhrelid \
INNER JOIN pg_class p ON p.oid = i.inhparent \
WHERE p.relname = 'messages' \
ORDER BY c.relname ASC";

/// SQL: List all currently attached child partitions of `audit_logs`.
pub const SQL_LIST_AUDIT_PARTITIONS: &str = "\
SELECT c.relname::TEXT \
FROM pg_inherits i \
INNER JOIN pg_class c ON c.oid = i.inhrelid \
INNER JOIN pg_class p ON p.oid = i.inhparent \
WHERE p.relname = 'audit_logs' \
ORDER BY c.relname ASC";

/// SQL: Delete a bounded batch of expired `message_idempotency` rows without holding long locks.
pub const SQL_DELETE_EXPIRED_IDEMPOTENCY_BATCH: &str = "\
DELETE FROM message_idempotency \
WHERE ctid IN ( \
    SELECT ctid FROM message_idempotency WHERE expires_at < $1 LIMIT $2 \
)";

/// SQL: Delete a bounded batch of expired `revoked_device_events` rows (`expires_at < cutoff`).
pub const SQL_DELETE_EXPIRED_REVOKED_DEVICES_BATCH: &str = "\
DELETE FROM revoked_device_events \
WHERE id IN ( \
    SELECT id FROM revoked_device_events WHERE expires_at < $1 LIMIT $2 \
)";

/// SQL: Delete a bounded batch of expired `password_reset_tokens` rows.
pub const SQL_DELETE_EXPIRED_PASSWORD_RESETS_BATCH: &str = "\
DELETE FROM password_reset_tokens \
WHERE id IN ( \
    SELECT id FROM password_reset_tokens WHERE expires_at < $1 LIMIT $2 \
)";

/// SQL: Delete a bounded batch of expired `message_tombstones` rows (90–180d retention).
pub const SQL_DELETE_EXPIRED_TOMBSTONES_BATCH: &str = "\
DELETE FROM message_tombstones \
WHERE id IN ( \
    SELECT id FROM message_tombstones WHERE expires_at < $1 LIMIT $2 \
)";

/// SQL: Select a bounded batch of orphan `UPLOADING` media objects older than 24h.
pub const SQL_SELECT_ORPHAN_MEDIA_BATCH: &str = "\
SELECT id, object_key, thumbnail_object_key \
FROM media_objects \
WHERE status = 'UPLOADING' AND created_at < $1 \
ORDER BY created_at ASC \
LIMIT $2";

/// SQL: Select a bounded batch of TTL-expired `MESSAGE` media objects (never `AVATAR`).
pub const SQL_SELECT_EXPIRED_MESSAGE_MEDIA_BATCH: &str = "\
SELECT id, object_key, thumbnail_object_key \
FROM media_objects \
WHERE status = 'READY' \
  AND usage_scope = 'MESSAGE' \
  AND expires_at < $1 \
ORDER BY expires_at ASC, created_at ASC \
LIMIT $2";

/// SQL: Select oldest `MESSAGE` media objects for `LocalFsStorage` Early Eviction (`> 75%` SSD).
pub const SQL_SELECT_EARLY_EVICTION_MEDIA_BATCH: &str = "\
SELECT id, object_key, thumbnail_object_key \
FROM media_objects \
WHERE status = 'READY' \
  AND usage_scope = 'MESSAGE' \
ORDER BY expires_at ASC, created_at ASC \
LIMIT $1";

/// SQL: Mark a batch of cleaned/evicted media rows as `EXPIRED`.
pub const SQL_MARK_MEDIA_EXPIRED_BATCH: &str = "\
UPDATE media_objects \
SET status = 'EXPIRED', deleted_at = $2 \
WHERE id = ANY($1::UUID[])";

/// Builds the canonical daily partition table name (`messages_YYYY_MM_DD`).
#[must_use]
pub fn daily_partition_name(date: NaiveDate) -> String {
    format!(
        "messages_{:04}_{:02}_{:02}",
        date.year(),
        date.month(),
        date.day()
    )
}

/// Parses a `messages_YYYY_MM_DD` partition name strictly into its [`NaiveDate`].
///
/// Rejects any non-canonical identifier to guarantee zero SQL injection surface.
#[must_use]
pub fn parse_daily_partition_name(name: &str) -> Option<NaiveDate> {
    let suffix = name.strip_prefix("messages_")?;
    if suffix.len() != 10 {
        return None;
    }
    let parts: Vec<&str> = suffix.split('_').collect();
    if parts.len() != 3 {
        return None;
    }
    let year: i32 = parts.first()?.parse().ok()?;
    let month: u32 = parts.get(1)?.parse().ok()?;
    let day: u32 = parts.get(2)?.parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

/// Builds the canonical monthly audit log partition table name (`audit_logs_YYYY_MM`).
#[must_use]
pub fn monthly_audit_partition_name(year: i32, month: u32) -> String {
    format!("audit_logs_{year:04}_{month:02}")
}

/// Parses an `audit_logs_YYYY_MM` partition name strictly into the first day of that month.
#[must_use]
pub fn parse_monthly_audit_partition_name(name: &str) -> Option<NaiveDate> {
    let suffix = name.strip_prefix("audit_logs_")?;
    if suffix.len() != 7 {
        return None;
    }
    let parts: Vec<&str> = suffix.split('_').collect();
    if parts.len() != 2 {
        return None;
    }
    let year: i32 = parts.first()?.parse().ok()?;
    let month: u32 = parts.get(1)?.parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, 1)
}

/// Computes `(year, month)` advanced by `delta_months`.
#[must_use]
pub fn add_months(year: i32, month: u32, delta_months: u32) -> (i32, u32) {
    let zero_based = month.saturating_sub(1).saturating_add(delta_months);
    let added_years = i32::try_from(zero_based / 12).unwrap_or(0);
    let next_month = (zero_based % 12) + 1;
    (year.saturating_add(added_years), next_month)
}

/// Generates the `CREATE TABLE IF NOT EXISTS` DDL for daily partition `messages_YYYY_MM_DD`.
pub fn sql_create_daily_partition(date: NaiveDate) -> Result<String, AppError> {
    let next_day = date
        .succ_opt()
        .ok_or_else(|| AppError::Internal(Box::new(std::io::Error::other("date overflow"))))?;
    let name = daily_partition_name(date);
    Ok(format!(
        "CREATE TABLE IF NOT EXISTS {name} PARTITION OF messages \
         FOR VALUES FROM ('{date} 00:00:00+00') TO ('{next_day} 00:00:00+00')"
    ))
}

/// Generates the `CREATE TABLE IF NOT EXISTS` DDL for monthly `audit_logs_YYYY_MM`.
pub fn sql_create_monthly_audit_partition(year: i32, month: u32) -> Result<String, AppError> {
    let start = NaiveDate::from_ymd_opt(year, month, 1).ok_or_else(|| AppError::InvalidInput {
        message: "invalid audit partition year/month".to_owned(),
    })?;
    let (next_year, next_month) = add_months(year, month, 1);
    let end = NaiveDate::from_ymd_opt(next_year, next_month, 1).ok_or_else(|| {
        AppError::Internal(Box::new(std::io::Error::other("audit date overflow")))
    })?;
    let name = monthly_audit_partition_name(year, month);
    Ok(format!(
        "CREATE TABLE IF NOT EXISTS {name} PARTITION OF audit_logs \
         FOR VALUES FROM ('{start} 00:00:00+00') TO ('{end} 00:00:00+00')"
    ))
}

/// Generates the exact SQL that updates `conversations.min_retained_seq_id` BEFORE detaching
/// an immutable expired daily partition (`database-design.md` §1.5).
pub fn sql_update_min_retained_for_partition(partition_name: &str) -> Result<String, AppError> {
    if parse_daily_partition_name(partition_name).is_none() {
        return Err(AppError::InvalidInput {
            message: format!("invalid daily partition name: {partition_name}"),
        });
    }
    Ok(format!(
        "WITH expired_bounds AS ( \
             SELECT conversation_id, timeline_epoch, MAX(seq_id) AS max_seq \
             FROM {partition_name} \
             GROUP BY conversation_id, timeline_epoch \
         ) \
         UPDATE conversations c \
            SET min_retained_seq_id = GREATEST(c.min_retained_seq_id, e.max_seq + 1), \
                updated_at = NOW() \
           FROM expired_bounds e \
          WHERE c.id = e.conversation_id \
            AND c.timeline_epoch = e.timeline_epoch"
    ))
}

/// Generates non-blocking `ALTER TABLE ... DETACH PARTITION ... CONCURRENTLY` DDL.
pub fn sql_detach_partition_concurrently(
    parent_table: &str,
    partition_name: &str,
) -> Result<String, AppError> {
    let valid = match parent_table {
        "messages" => parse_daily_partition_name(partition_name).is_some(),
        "audit_logs" => parse_monthly_audit_partition_name(partition_name).is_some(),
        _ => false,
    };
    if !valid {
        return Err(AppError::InvalidInput {
            message: format!("invalid partition {partition_name} for parent {parent_table}"),
        });
    }
    Ok(format!(
        "ALTER TABLE {parent_table} DETACH PARTITION {partition_name} CONCURRENTLY"
    ))
}

/// Generates `DROP TABLE IF EXISTS <partition>` DDL after `DETACH CONCURRENTLY`.
pub fn sql_drop_partition(partition_name: &str) -> Result<String, AppError> {
    if parse_daily_partition_name(partition_name).is_none()
        && parse_monthly_audit_partition_name(partition_name).is_none()
    {
        return Err(AppError::InvalidInput {
            message: format!("invalid partition name for drop: {partition_name}"),
        });
    }
    Ok(format!("DROP TABLE IF EXISTS {partition_name}"))
}

/// Returns the list of future dates (`today ..= today + 3 days`) that must exist.
#[must_use]
pub fn dates_to_precreate(today: NaiveDate) -> Vec<NaiveDate> {
    (0..=PRECREATE_FUTURE_DAYS)
        .filter_map(|offset| today.checked_add_days(chrono::Days::new(u64::try_from(offset).ok()?)))
        .collect()
}

/// Determines whether a daily partition date is strictly older than the configured `ttl_days`.
#[must_use]
pub fn is_daily_partition_expired(
    partition_date: NaiveDate,
    today: NaiveDate,
    ttl_days: u16,
) -> bool {
    let Some(cutoff) = today.checked_sub_days(chrono::Days::new(u64::from(ttl_days))) else {
        return false;
    };
    partition_date < cutoff
}

/// Media candidate selected for orphan cleanup, TTL expiration, or Early Eviction.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct MediaGcCandidate {
    pub id: Uuid,
    pub object_key: String,
    pub thumbnail_object_key: Option<String>,
}

impl MediaGcCandidate {
    /// Collects both primary `object_key` and optional `thumbnail_object_key` for physical deletion.
    #[must_use]
    pub fn all_object_keys(&self) -> Vec<String> {
        let mut keys = Vec::with_capacity(2);
        keys.push(self.object_key.clone());
        if let Some(thumb) = &self.thumbnail_object_key {
            keys.push(thumb.clone());
        }
        keys
    }
}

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

/// Tuning knobs for [`TtlGcRunner`] (pause intervals can be set to zero in tests).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TtlGcOptions {
    pub aux_batch_pause: Duration,
    pub media_batch_pause: Duration,
    pub early_eviction_high_pct: f64,
    pub early_eviction_low_pct: f64,
    pub audit_retention_days: i64,
}

impl Default for TtlGcOptions {
    fn default() -> Self {
        Self {
            aux_batch_pause: Duration::from_millis(100),
            media_batch_pause: Duration::from_millis(150),
            early_eviction_high_pct: EARLY_EVICTION_HIGH_WATERMARK_PCT,
            early_eviction_low_pct: EARLY_EVICTION_LOW_WATERMARK_PCT,
            audit_retention_days: AUDIT_LOG_RETENTION_DAYS,
        }
    }
}

/// Summary report emitted after a successful [`TtlGcRunner::run_cycle`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GcCycleReport {
    pub precreated_message_partitions: Vec<String>,
    pub dropped_message_partitions: Vec<String>,
    pub updated_min_retained_conversations: u64,
    pub precreated_audit_partitions: Vec<String>,
    pub dropped_audit_partitions: Vec<String>,
    pub deleted_idempotency_rows: u64,
    pub deleted_revoked_device_rows: u64,
    pub deleted_password_reset_rows: u64,
    pub deleted_tombstone_rows: u64,
    pub cleaned_orphan_media: u64,
    pub expired_ttl_media: u64,
    pub early_evicted_media: u64,
}

/// Persistence boundary for [`TtlGcRunner`].
#[async_trait]
pub trait TtlGcStore: Send + Sync + fmt::Debug {
    async fn ensure_daily_message_partition(&self, date: NaiveDate) -> Result<String, AppError>;
    async fn list_daily_message_partitions(&self) -> Result<Vec<String>, AppError>;
    async fn update_min_retained_for_partition(
        &self,
        partition_name: &str,
    ) -> Result<u64, AppError>;
    async fn detach_and_drop_message_partition(&self, partition_name: &str)
    -> Result<(), AppError>;

    async fn ensure_monthly_audit_partition(
        &self,
        year: i32,
        month: u32,
    ) -> Result<String, AppError>;
    async fn list_monthly_audit_partitions(&self) -> Result<Vec<String>, AppError>;
    async fn detach_and_drop_audit_partition(&self, partition_name: &str) -> Result<(), AppError>;

    async fn delete_expired_idempotency_batch(
        &self,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError>;
    async fn delete_expired_revoked_devices_batch(
        &self,
        cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError>;
    async fn delete_expired_password_resets_batch(
        &self,
        cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError>;
    async fn delete_expired_tombstones_batch(
        &self,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError>;

    async fn select_orphan_media_batch(
        &self,
        created_before: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError>;
    async fn select_expired_message_media_batch(
        &self,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError>;
    async fn select_early_eviction_media_batch(
        &self,
        limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError>;
    async fn mark_media_expired_batch(
        &self,
        ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<u64, AppError>;
}

/// `PostgreSQL` 18 implementation of [`TtlGcStore`].
#[derive(Debug, Clone)]
pub struct PgTtlGcStore {
    pool: PgPool,
}

impl PgTtlGcStore {
    /// Creates a `PostgreSQL` TTL GC store backed by `pool`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl TtlGcStore for PgTtlGcStore {
    async fn ensure_daily_message_partition(&self, date: NaiveDate) -> Result<String, AppError> {
        let ddl = sql_create_daily_partition(date)?;
        sqlx::query(AssertSqlSafe(ddl))
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(daily_partition_name(date))
    }

    async fn list_daily_message_partitions(&self) -> Result<Vec<String>, AppError> {
        let rows: Vec<(String,)> = sqlx::query_as(SQL_LIST_MESSAGE_PARTITIONS)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(rows.into_iter().map(|(name,)| name).collect())
    }

    async fn update_min_retained_for_partition(
        &self,
        partition_name: &str,
    ) -> Result<u64, AppError> {
        let sql = sql_update_min_retained_for_partition(partition_name)?;
        let result = sqlx::query(AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(result.rows_affected())
    }

    async fn detach_and_drop_message_partition(
        &self,
        partition_name: &str,
    ) -> Result<(), AppError> {
        let detach_sql = sql_detach_partition_concurrently("messages", partition_name)?;
        let drop_sql = sql_drop_partition(partition_name)?;
        // PostgreSQL requires `DETACH PARTITION CONCURRENTLY` outside any explicit transaction block.
        sqlx::query(AssertSqlSafe(detach_sql))
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        sqlx::query(AssertSqlSafe(drop_sql))
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(())
    }

    async fn ensure_monthly_audit_partition(
        &self,
        year: i32,
        month: u32,
    ) -> Result<String, AppError> {
        let ddl = sql_create_monthly_audit_partition(year, month)?;
        sqlx::query(AssertSqlSafe(ddl))
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(monthly_audit_partition_name(year, month))
    }

    async fn list_monthly_audit_partitions(&self) -> Result<Vec<String>, AppError> {
        let rows: Vec<(String,)> = sqlx::query_as(SQL_LIST_AUDIT_PARTITIONS)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(rows.into_iter().map(|(name,)| name).collect())
    }

    async fn detach_and_drop_audit_partition(&self, partition_name: &str) -> Result<(), AppError> {
        let detach_sql = sql_detach_partition_concurrently("audit_logs", partition_name)?;
        let drop_sql = sql_drop_partition(partition_name)?;
        sqlx::query(AssertSqlSafe(detach_sql))
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        sqlx::query(AssertSqlSafe(drop_sql))
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(())
    }

    async fn delete_expired_idempotency_batch(
        &self,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        let res = sqlx::query(SQL_DELETE_EXPIRED_IDEMPOTENCY_BATCH)
            .bind(now)
            .bind(limit)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(res.rows_affected())
    }

    async fn delete_expired_revoked_devices_batch(
        &self,
        cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        let res = sqlx::query(SQL_DELETE_EXPIRED_REVOKED_DEVICES_BATCH)
            .bind(cutoff)
            .bind(limit)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(res.rows_affected())
    }

    async fn delete_expired_password_resets_batch(
        &self,
        cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        let res = sqlx::query(SQL_DELETE_EXPIRED_PASSWORD_RESETS_BATCH)
            .bind(cutoff)
            .bind(limit)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(res.rows_affected())
    }

    async fn delete_expired_tombstones_batch(
        &self,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        let res = sqlx::query(SQL_DELETE_EXPIRED_TOMBSTONES_BATCH)
            .bind(now)
            .bind(limit)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(res.rows_affected())
    }

    async fn select_orphan_media_batch(
        &self,
        created_before: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError> {
        sqlx::query_as::<_, MediaGcCandidate>(SQL_SELECT_ORPHAN_MEDIA_BATCH)
            .bind(created_before)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn select_expired_message_media_batch(
        &self,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError> {
        sqlx::query_as::<_, MediaGcCandidate>(SQL_SELECT_EXPIRED_MESSAGE_MEDIA_BATCH)
            .bind(now)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn select_early_eviction_media_batch(
        &self,
        limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError> {
        sqlx::query_as::<_, MediaGcCandidate>(SQL_SELECT_EARLY_EVICTION_MEDIA_BATCH)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn mark_media_expired_batch(
        &self,
        ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<u64, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let res = sqlx::query(SQL_MARK_MEDIA_EXPIRED_BATCH)
            .bind(ids)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(res.rows_affected())
    }
}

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
                Ok(report)
            }
            Err(err) => {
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
                Err(err)
            }
        }
    }

    async fn execute_cycle_inner(&self) -> Result<GcCycleReport, AppError> {
        let now = self.clock.now_utc();
        let today = now.date_naive();
        let ttl_days = self.config_store.load().server_ttl_days;
        let mut report = GcCycleReport::default();

        // 1. Pre-create future daily message partitions (`today ..= today + 3 days`).
        for date in dates_to_precreate(today) {
            let name = self.store.ensure_daily_message_partition(date).await?;
            report.precreated_message_partitions.push(name);
        }

        // 2. For each expired daily partition: update `min_retained_seq_id` FIRST, then
        //    `DETACH PARTITION CONCURRENTLY` + `DROP TABLE`.
        let attached_msg_parts = self.store.list_daily_message_partitions().await?;
        for part_name in attached_msg_parts {
            let Some(part_date) = parse_daily_partition_name(&part_name) else {
                continue;
            };
            if is_daily_partition_expired(part_date, today, ttl_days) {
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
        }

        // 3. Pre-create & expire monthly `audit_logs_YYYY_MM` partitions (180d retention).
        self.maintain_audit_partitions(today, &mut report).await?;

        // 4. Batched cleanup of auxiliary tables (small batches + pause to avoid long locks).
        self.cleanup_auxiliary_tables(now, &mut report).await?;

        // 5. Media cleanup: 24h orphans (main + thumbnail), expired TTL `MESSAGE` media,
        //    and Early Eviction (> 75% -> <= 65%) for `LocalFsStorage`.
        self.cleanup_media(now, &mut report).await?;

        Ok(report)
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
        let cutoff = today
            .checked_sub_days(chrono::Days::new(
                u64::try_from(self.options.audit_retention_days.max(1)).unwrap_or(180),
            ))
            .unwrap_or(today);
        let attached = self.store.list_monthly_audit_partitions().await?;
        for part_name in attached {
            let Some(month_start) = parse_monthly_audit_partition_name(&part_name) else {
                continue;
            };
            let (next_y, next_m) = add_months(month_start.year(), month_start.month(), 1);
            let month_end = NaiveDate::from_ymd_opt(next_y, next_m, 1).unwrap_or(month_start);
            if month_end <= cutoff {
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
        let batch_u64 = u64::try_from(AUX_DELETE_BATCH_SIZE).unwrap_or(1_000);

        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let deleted = self
                .store
                .delete_expired_idempotency_batch(now, AUX_DELETE_BATCH_SIZE)
                .await?;
            report.deleted_idempotency_rows =
                report.deleted_idempotency_rows.saturating_add(deleted);
            if deleted < batch_u64 {
                break;
            }
            self.pause(self.options.aux_batch_pause).await;
        }

        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let deleted = self
                .store
                .delete_expired_revoked_devices_batch(aux_cutoff, AUX_DELETE_BATCH_SIZE)
                .await?;
            report.deleted_revoked_device_rows =
                report.deleted_revoked_device_rows.saturating_add(deleted);
            if deleted < batch_u64 {
                break;
            }
            self.pause(self.options.aux_batch_pause).await;
        }

        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let deleted = self
                .store
                .delete_expired_password_resets_batch(aux_cutoff, AUX_DELETE_BATCH_SIZE)
                .await?;
            report.deleted_password_reset_rows =
                report.deleted_password_reset_rows.saturating_add(deleted);
            if deleted < batch_u64 {
                break;
            }
            self.pause(self.options.aux_batch_pause).await;
        }

        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let deleted = self
                .store
                .delete_expired_tombstones_batch(now, AUX_DELETE_BATCH_SIZE)
                .await?;
            report.deleted_tombstone_rows = report.deleted_tombstone_rows.saturating_add(deleted);
            if deleted < batch_u64 {
                break;
            }
            self.pause(self.options.aux_batch_pause).await;
        }

        Ok(())
    }

    async fn cleanup_media(
        &self,
        now: DateTime<Utc>,
        report: &mut GcCycleReport,
    ) -> Result<(), AppError> {
        let batch_usize = usize::try_from(MEDIA_GC_BATCH_SIZE).unwrap_or(500);
        let orphan_cutoff = now - chrono::Duration::hours(ORPHAN_MEDIA_GRACE_HOURS);

        // 5a. Orphan `UPLOADING` media older than 24h -> delete main + thumbnail, mark `EXPIRED`.
        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let batch = self
                .store
                .select_orphan_media_batch(orphan_cutoff, MEDIA_GC_BATCH_SIZE)
                .await?;
            if batch.is_empty() {
                break;
            }
            let count = self.delete_and_expire_media(&batch, true, now).await?;
            report.cleaned_orphan_media = report.cleaned_orphan_media.saturating_add(count);
            if batch.len() < batch_usize {
                break;
            }
            self.pause(self.options.media_batch_pause).await;
        }

        // 5b. TTL-expired `MESSAGE` media (never `AVATAR`).
        // S3/R2 Lifecycle handles physical deletion on `msg/`; LocalFs deletes physically here.
        let delete_physical_on_ttl = self.storage.backend_kind() == StorageBackendKind::LocalFs;
        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let batch = self
                .store
                .select_expired_message_media_batch(now, MEDIA_GC_BATCH_SIZE)
                .await?;
            if batch.is_empty() {
                break;
            }
            let count = self
                .delete_and_expire_media(&batch, delete_physical_on_ttl, now)
                .await?;
            report.expired_ttl_media = report.expired_ttl_media.saturating_add(count);
            if batch.len() < batch_usize {
                break;
            }
            self.pause(self.options.media_batch_pause).await;
        }

        // 5c. Early Eviction for `LocalFsStorage` when `media_disk_usage_pct > 75%` until `<= 65%`.
        if self.storage.backend_kind() == StorageBackendKind::LocalFs {
            let mut usage_pct = self.disk_probe.media_disk_usage_pct()?;
            metrics::gauge!("media_disk_usage_pct").set(usage_pct);
            if usage_pct > self.options.early_eviction_high_pct {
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
                    report.early_evicted_media = report.early_evicted_media.saturating_add(evicted);
                    metrics::counter!("early_eviction_total").increment(evicted);
                    usage_pct = self.disk_probe.media_disk_usage_pct()?;
                    metrics::gauge!("media_disk_usage_pct").set(usage_pct);
                    self.pause(self.options.media_batch_pause).await;
                }
            }
        }

        Ok(())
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use async_trait::async_trait;
    use chat_common::clock::FixedClock;
    use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
    use chat_common::error::AppError;
    use chat_common::storage::{LocalFsStorage, ObjectStorage as _};
    use chrono::{DateTime, NaiveDate, TimeZone, Utc};
    use tempfile::tempdir;
    use tokio::sync::Mutex;
    use uuid::Uuid;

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
        async fn ensure_daily_message_partition(
            &self,
            date: NaiveDate,
        ) -> Result<String, AppError> {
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

        async fn detach_and_drop_audit_partition(
            &self,
            partition_name: &str,
        ) -> Result<(), AppError> {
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

    #[tokio::test]
    async fn ttl_gc_precreates_3_future_days_updates_min_retained_before_drop_and_cleans_media() {
        // Arrange: today = 2026-11-21, ttl_days = 14 -> cutoff = 2026-11-07
        // `messages_2026_11_06` is expired (< 2026-11-07); `messages_2026_11_07` is still retained.
        let dir = tempdir().unwrap();
        let storage = Arc::new(LocalFsStorage::new(dir.path(), "https://chat.local"));
        let orphan_main = "msg/2026-11-19/orphan.png";
        let orphan_thumb = "msg/2026-11-19/orphan_thumb.webp";
        let evict_main = "msg/2026-11-10/old.bin";
        let evict_thumb = "msg/2026-11-10/old_thumb.webp";
        let avatar_file = "avatar/user-1/avatar.png";
        storage.write_bytes(orphan_main, b"orphan").await.unwrap();
        storage.write_bytes(orphan_thumb, b"thumb").await.unwrap();
        storage.write_bytes(evict_main, b"old-data").await.unwrap();
        storage
            .write_bytes(evict_thumb, b"old-thumb")
            .await
            .unwrap();
        storage.write_bytes(avatar_file, b"keep-me").await.unwrap();

        let store = Arc::new(MockGcStore::new(MockGcState {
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
        }));

        let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
        let clock = Arc::new(FixedClock::new(
            Utc.with_ymd_and_hms(2026, 11, 21, 0, 5, 0).unwrap(),
        ));
        // Disk starts at 78% (> 75% trigger) and drops to 64% (<= 65% target) after 1 eviction batch.
        let disk_probe = Arc::new(MockDiskProbe::sequence(vec![78.0, 64.0]));
        let alert_sink = Arc::new(RecordingAlertSink::default());
        let runner = TtlGcRunner::new(
            Arc::clone(&store),
            Arc::clone(&storage) as Arc<_>,
            config_store,
            clock,
            disk_probe,
            Arc::clone(&alert_sink) as Arc<_>,
            TtlGcOptions {
                aux_batch_pause: Duration::ZERO,
                media_batch_pause: Duration::ZERO,
                ..TtlGcOptions::default()
            },
        );

        // Act
        let report = runner.run_cycle().await.unwrap();

        // Assert: future +3 days pre-created
        assert_eq!(
            report.precreated_message_partitions,
            vec![
                "messages_2026_11_21",
                "messages_2026_11_22",
                "messages_2026_11_23",
                "messages_2026_11_24",
            ]
        );
        // Expired partition dropped while boundary partition kept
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

        // Strict ordering proof: `update_min_retained` MUST precede `detach_drop`!
        let ops = store.state.lock().await.operations_log.clone();
        let idx_update = ops
            .iter()
            .position(|op| op == "update_min_retained:messages_2026_11_06")
            .unwrap();
        let idx_drop = ops
            .iter()
            .position(|op| op == "detach_drop:messages_2026_11_06")
            .unwrap();
        assert!(idx_update < idx_drop);

        // Both main & thumbnail deleted on LocalFs; AVATAR untouched!
        assert!(storage.head_object(orphan_main).await.unwrap().is_none());
        assert!(storage.head_object(orphan_thumb).await.unwrap().is_none());
        assert!(storage.head_object(evict_main).await.unwrap().is_none());
        assert!(storage.head_object(evict_thumb).await.unwrap().is_none());
        assert!(storage.head_object(avatar_file).await.unwrap().is_some());
        assert!(alert_sink.alerts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn ttl_gc_emits_alert_on_two_consecutive_failures_and_resets_on_recovery() {
        // Arrange
        let dir = tempdir().unwrap();
        let storage = Arc::new(LocalFsStorage::new(dir.path(), "https://chat.local"));
        let store = Arc::new(MockGcStore::new(MockGcState::default()));
        store.fail_next.store(true, Ordering::SeqCst);

        let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
        let clock = Arc::new(FixedClock::new(
            Utc.with_ymd_and_hms(2026, 11, 22, 0, 5, 0).unwrap(),
        ));
        let alert_sink = Arc::new(RecordingAlertSink::default());
        let runner = TtlGcRunner::new(
            Arc::clone(&store),
            storage,
            config_store,
            clock,
            Arc::new(MockDiskProbe::sequence(vec![20.0])),
            Arc::clone(&alert_sink) as Arc<_>,
            TtlGcOptions {
                aux_batch_pause: Duration::ZERO,
                media_batch_pause: Duration::ZERO,
                ..TtlGcOptions::default()
            },
        );

        // Act: fail #1 (no alert), fail #2 (alert!), then recover (counter resets to 0)
        assert!(runner.run_cycle().await.is_err());
        assert_eq!(runner.consecutive_failures(), 1);
        assert!(alert_sink.alerts.lock().unwrap().is_empty());

        assert!(runner.run_cycle().await.is_err());
        assert_eq!(runner.consecutive_failures(), 2);
        assert_eq!(alert_sink.alerts.lock().unwrap().len(), 1);
        assert_eq!(alert_sink.alerts.lock().unwrap()[0].0, 2);

        store.fail_next.store(false, Ordering::SeqCst);
        runner.run_cycle().await.unwrap();

        // Assert
        assert_eq!(runner.consecutive_failures(), 0);
    }

    #[test]
    fn partition_sql_builders_validate_identifiers_and_generate_exact_ddl() {
        // Arrange
        let date = NaiveDate::from_ymd_opt(2026, 11, 6).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();

        // Act
        let create_sql = sql_create_daily_partition(date).unwrap();
        let min_ret_sql = sql_update_min_retained_for_partition("messages_2026_11_06").unwrap();
        let detach_sql =
            sql_detach_partition_concurrently("messages", "messages_2026_11_06").unwrap();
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
}

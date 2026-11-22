//! Pure domain logic for daily/monthly partition naming, DDL generation, and expiry rules
//! (0% SQL execution, 0% Clock).

use std::time::Duration;

use chrono::{Datelike, NaiveDate};

use chat_common::error::AppError;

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

/// Tuning knobs for [`super::TtlGcRunner`] (pause intervals can be set to zero in tests).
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

/// Summary report emitted after a successful [`super::TtlGcRunner::run_cycle`].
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

/// Determines whether a monthly audit partition ended on or before the retention cutoff.
#[must_use]
pub(super) fn is_monthly_audit_partition_expired(
    month_start: NaiveDate,
    today: NaiveDate,
    retention_days: i64,
) -> bool {
    let cutoff = today
        .checked_sub_days(chrono::Days::new(
            u64::try_from(retention_days.max(1)).unwrap_or(180),
        ))
        .unwrap_or(today);
    let (next_y, next_m) = add_months(month_start.year(), month_start.month(), 1);
    let month_end = NaiveDate::from_ymd_opt(next_y, next_m, 1).unwrap_or(month_start);
    month_end <= cutoff
}

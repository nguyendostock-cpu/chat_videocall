//! `PostgreSQL` 18 persistence adapter for [`super::TtlGcRunner`].

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{AssertSqlSafe, FromRow, PgPool};
use uuid::Uuid;

use chat_common::error::AppError;

use super::domain::{
    daily_partition_name, monthly_audit_partition_name, sql_create_daily_partition,
    sql_create_monthly_audit_partition, sql_detach_partition_concurrently, sql_drop_partition,
    sql_update_min_retained_for_partition,
};
use crate::map_sqlx_error;

mod sql;

pub use sql::{
    SQL_DELETE_EXPIRED_IDEMPOTENCY_BATCH, SQL_DELETE_EXPIRED_PASSWORD_RESETS_BATCH,
    SQL_DELETE_EXPIRED_REVOKED_DEVICES_BATCH, SQL_DELETE_EXPIRED_TOMBSTONES_BATCH,
    SQL_LIST_AUDIT_PARTITIONS, SQL_LIST_MESSAGE_PARTITIONS, SQL_MARK_MEDIA_EXPIRED_BATCH,
    SQL_SELECT_EARLY_EVICTION_MEDIA_BATCH, SQL_SELECT_EXPIRED_MESSAGE_MEDIA_BATCH,
    SQL_SELECT_ORPHAN_MEDIA_BATCH,
};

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

/// Persistence boundary for [`super::TtlGcRunner`].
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

    async fn exec_delete_batch(
        &self,
        sql: &'static str,
        cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        let res = sqlx::query(sql)
            .bind(cutoff)
            .bind(limit)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(res.rows_affected())
    }

    async fn detach_and_drop(
        &self,
        parent_table: &str,
        partition_name: &str,
    ) -> Result<(), AppError> {
        let detach_sql = sql_detach_partition_concurrently(parent_table, partition_name)?;
        let drop_sql = sql_drop_partition(partition_name)?;
        // PostgreSQL requires `DETACH PARTITION CONCURRENTLY` outside any explicit transaction block.
        sqlx::query(AssertSqlSafe(detach_sql))
            .execute(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        sqlx::query(AssertSqlSafe(drop_sql))
            .execute(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(())
    }
}

#[async_trait]
impl TtlGcStore for PgTtlGcStore {
    async fn ensure_daily_message_partition(&self, date: NaiveDate) -> Result<String, AppError> {
        let ddl = sql_create_daily_partition(date)?;
        sqlx::query(AssertSqlSafe(ddl))
            .execute(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(daily_partition_name(date))
    }

    async fn list_daily_message_partitions(&self) -> Result<Vec<String>, AppError> {
        let rows: Vec<(String,)> = sqlx::query_as(SQL_LIST_MESSAGE_PARTITIONS)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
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
            .map_err(map_sqlx_error)?;
        Ok(result.rows_affected())
    }

    async fn detach_and_drop_message_partition(
        &self,
        partition_name: &str,
    ) -> Result<(), AppError> {
        self.detach_and_drop("messages", partition_name).await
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
            .map_err(map_sqlx_error)?;
        Ok(monthly_audit_partition_name(year, month))
    }

    async fn list_monthly_audit_partitions(&self) -> Result<Vec<String>, AppError> {
        let rows: Vec<(String,)> = sqlx::query_as(SQL_LIST_AUDIT_PARTITIONS)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(rows.into_iter().map(|(name,)| name).collect())
    }

    async fn detach_and_drop_audit_partition(&self, partition_name: &str) -> Result<(), AppError> {
        self.detach_and_drop("audit_logs", partition_name).await
    }

    async fn delete_expired_idempotency_batch(
        &self,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        self.exec_delete_batch(SQL_DELETE_EXPIRED_IDEMPOTENCY_BATCH, now, limit)
            .await
    }

    async fn delete_expired_revoked_devices_batch(
        &self,
        cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        self.exec_delete_batch(SQL_DELETE_EXPIRED_REVOKED_DEVICES_BATCH, cutoff, limit)
            .await
    }

    async fn delete_expired_password_resets_batch(
        &self,
        cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        self.exec_delete_batch(SQL_DELETE_EXPIRED_PASSWORD_RESETS_BATCH, cutoff, limit)
            .await
    }

    async fn delete_expired_tombstones_batch(
        &self,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<u64, AppError> {
        self.exec_delete_batch(SQL_DELETE_EXPIRED_TOMBSTONES_BATCH, now, limit)
            .await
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
            .map_err(map_sqlx_error)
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
            .map_err(map_sqlx_error)
    }

    async fn select_early_eviction_media_batch(
        &self,
        limit: i64,
    ) -> Result<Vec<MediaGcCandidate>, AppError> {
        sqlx::query_as::<_, MediaGcCandidate>(SQL_SELECT_EARLY_EVICTION_MEDIA_BATCH)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx_error)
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
            .map_err(map_sqlx_error)?;
        Ok(res.rows_affected())
    }
}

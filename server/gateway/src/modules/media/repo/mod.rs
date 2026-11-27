//! Persistence boundary, `PostgreSQL` adapter and in-memory test repository for media (`WP-06`).

mod in_memory_repo;
mod pg_repo;

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use uuid::Uuid;

use chat_common::error::AppError;

use super::types::{MediaObjectRecord, NewMediaObject};

pub use in_memory_repo::InMemoryMediaRepository;
pub use pg_repo::{PgMediaRepository, SQL_REFUND_DAILY_MEDIA_QUOTA, SQL_RESERVE_DAILY_MEDIA_QUOTA};

/// Persistence boundary for `/api/v1/media/*`.
#[async_trait]
pub trait MediaRepository: Send + Sync + fmt::Debug {
    /// Returns the caller's role in `conversation_id` if they are a member, else `None`.
    async fn member_role(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<String>, AppError>;

    /// Atomically reserves `bytes` in `user_media_quotas` (`<= 100 MiB/day`).
    async fn reserve_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<Option<u64>, AppError>;

    /// Refunds previously reserved quota strictly on internal `5xx` server/storage errors.
    async fn refund_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;

    /// Inserts a new `status = 'UPLOADING'` row into `media_objects`.
    async fn insert_media_object(&self, obj: &NewMediaObject) -> Result<(), AppError>;

    /// Fetches a `media_objects` row by ID.
    async fn get_media_object(&self, media_id: Uuid)
    -> Result<Option<MediaObjectRecord>, AppError>;

    /// Fetches a `media_objects` row by `(uploader_id, idempotency_key)` (`MAJ-W52-04`).
    async fn find_by_idempotency_key(
        &self,
        uploader_id: Uuid,
        idempotency_key: &str,
    ) -> Result<Option<MediaObjectRecord>, AppError>;

    /// Transitions a `media_objects` row to `status = 'READY'`.
    async fn mark_ready(
        &self,
        media_id: Uuid,
        detected_mime: &str,
        actual_size_bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;

    /// Marks a `media_objects` row as `status = 'REVOKED'` (invalid/spoofed upload).
    async fn mark_revoked(&self, media_id: Uuid, now: DateTime<Utc>) -> Result<(), AppError>;
}

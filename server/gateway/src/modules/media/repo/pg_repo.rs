//! `PostgreSQL` 18 implementation of [`super::MediaRepository`] (`WP-06`, `HRK-G2-01`).

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::config::MAX_DAILY_MEDIA_QUOTA_BYTES;
use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::super::types::{MediaObjectRecord, NewMediaObject};
use super::MediaRepository;

/// SQL: Atomic daily quota reservation (`<= 100 MiB/day/user`, `HRK-G2-01`).
pub const SQL_RESERVE_DAILY_MEDIA_QUOTA: &str = "\
INSERT INTO user_media_quotas (user_id, quota_date, used_bytes, updated_at) \
VALUES ($1, $2, $3, $4) \
ON CONFLICT (user_id, quota_date) \
DO UPDATE SET \
    used_bytes = user_media_quotas.used_bytes + EXCLUDED.used_bytes, \
    updated_at = EXCLUDED.updated_at \
WHERE user_media_quotas.used_bytes + EXCLUDED.used_bytes <= 104857600 \
RETURNING used_bytes";

/// SQL: Refund daily media quota strictly on internal `5xx` server/storage failures (`gate-2-critique.md` §5 #2).
pub const SQL_REFUND_DAILY_MEDIA_QUOTA: &str = "\
UPDATE user_media_quotas \
SET used_bytes = GREATEST(0, used_bytes - $3), \
    updated_at = $4 \
WHERE user_id = $1 AND quota_date = $2";

const SQL_SELECT_MEMBER_ROLE: &str = "\
SELECT role FROM conversation_members WHERE conversation_id = $1 AND user_id = $2";

const SQL_INSERT_MEDIA_OBJECT: &str = "\
INSERT INTO media_objects (
    id, usage_scope, conversation_id, uploader_id, storage_backend,
    object_key, thumbnail_object_key, file_name, declared_size_bytes,
    sha256_hex, thumbnail_sha256_hex, media_kind, width, height, status, expires_at, created_at,
    idempotency_key, is_encrypted
) VALUES (
    $1, $2, $3, $4, $5,
    $6, $7, $8, $9,
    $10, $11, $12, $13, $14, 'UPLOADING', $15, $16,
    $17, $18
)";

const SQL_GET_MEDIA_OBJECT: &str = "\
SELECT id, usage_scope, conversation_id, uploader_id, storage_backend,
       object_key, thumbnail_object_key, file_name, declared_size_bytes,
       actual_size_bytes, detected_mime, sha256_hex, thumbnail_sha256_hex,
       media_kind, width, height, status, expires_at, created_at, completed_at,
       idempotency_key, is_encrypted
FROM media_objects
WHERE id = $1";

const SQL_FIND_MEDIA_BY_IDEMPOTENCY_KEY: &str = "\
SELECT id, usage_scope, conversation_id, uploader_id, storage_backend,
       object_key, thumbnail_object_key, file_name, declared_size_bytes,
       actual_size_bytes, detected_mime, sha256_hex, thumbnail_sha256_hex,
       media_kind, width, height, status, expires_at, created_at, completed_at,
       idempotency_key, is_encrypted
FROM media_objects
WHERE uploader_id = $1 AND idempotency_key = $2";

const SQL_MARK_MEDIA_READY: &str = "\
UPDATE media_objects
SET status = 'READY', detected_mime = $2, actual_size_bytes = $3, completed_at = $4
WHERE id = $1";

const SQL_MARK_MEDIA_REVOKED: &str = "\
UPDATE media_objects SET status = 'REVOKED', deleted_at = $2 WHERE id = $1";

/// `PostgreSQL` 18 implementation of [`MediaRepository`].
#[derive(Debug, Clone)]
pub struct PgMediaRepository {
    pool: PgPool,
}

impl PgMediaRepository {
    /// Creates a new `PostgreSQL` media repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl MediaRepository for PgMediaRepository {
    async fn member_role(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<String>, AppError> {
        let row: Option<(String,)> = sqlx::query_as(SQL_SELECT_MEMBER_ROLE)
            .bind(conversation_id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(row.map(|(role,)| role))
    }

    async fn reserve_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<Option<u64>, AppError> {
        if bytes > MAX_DAILY_MEDIA_QUOTA_BYTES {
            return Ok(None);
        }
        let bytes_i64 = i64::try_from(bytes).map_err(|_| AppError::InvalidInput {
            message: "quota bytes overflow".to_owned(),
        })?;
        let row: Option<(i64,)> = sqlx::query_as(SQL_RESERVE_DAILY_MEDIA_QUOTA)
            .bind(user_id)
            .bind(quota_date)
            .bind(bytes_i64)
            .bind(now)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(row.and_then(|(used,)| u64::try_from(used).ok()))
    }

    async fn refund_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let bytes_i64 = i64::try_from(bytes).unwrap_or(i64::MAX);
        sqlx::query(SQL_REFUND_DAILY_MEDIA_QUOTA)
            .bind(user_id)
            .bind(quota_date)
            .bind(bytes_i64)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(())
    }

    async fn insert_media_object(&self, obj: &NewMediaObject) -> Result<(), AppError> {
        let declared_i64 =
            i64::try_from(obj.declared_size_bytes).map_err(|_| AppError::InvalidInput {
                message: "declared_size_bytes overflow".to_owned(),
            })?;
        let width_i32 = obj.width.and_then(|w| i32::try_from(w).ok());
        let height_i32 = obj.height.and_then(|h| i32::try_from(h).ok());

        sqlx::query(SQL_INSERT_MEDIA_OBJECT)
            .bind(obj.id)
            .bind(obj.usage_scope.as_db_str())
            .bind(obj.conversation_id)
            .bind(obj.uploader_id)
            .bind(obj.storage_backend.as_db_str())
            .bind(&obj.object_key)
            .bind(obj.thumbnail_object_key.as_deref())
            .bind(&obj.file_name)
            .bind(declared_i64)
            .bind(&obj.sha256_hex)
            .bind(obj.thumbnail_sha256_hex.as_deref())
            .bind(obj.media_kind.as_db_str())
            .bind(width_i32)
            .bind(height_i32)
            .bind(obj.expires_at)
            .bind(obj.created_at)
            .bind(obj.idempotency_key.as_deref())
            .bind(obj.is_encrypted)
            .execute(&self.pool)
            .await
            .map_err(map_insert_media_error)?;
        Ok(())
    }

    async fn get_media_object(
        &self,
        media_id: Uuid,
    ) -> Result<Option<MediaObjectRecord>, AppError> {
        sqlx::query_as::<_, MediaObjectRecord>(SQL_GET_MEDIA_OBJECT)
            .bind(media_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)
    }

    async fn find_by_idempotency_key(
        &self,
        uploader_id: Uuid,
        idempotency_key: &str,
    ) -> Result<Option<MediaObjectRecord>, AppError> {
        sqlx::query_as::<_, MediaObjectRecord>(SQL_FIND_MEDIA_BY_IDEMPOTENCY_KEY)
            .bind(uploader_id)
            .bind(idempotency_key)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)
    }

    async fn mark_ready(
        &self,
        media_id: Uuid,
        detected_mime: &str,
        actual_size_bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let actual_i64 = i64::try_from(actual_size_bytes).map_err(|_| AppError::InvalidInput {
            message: "actual_size_bytes overflow".to_owned(),
        })?;
        sqlx::query(SQL_MARK_MEDIA_READY)
            .bind(media_id)
            .bind(detected_mime)
            .bind(actual_i64)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(())
    }

    async fn mark_revoked(&self, media_id: Uuid, now: DateTime<Utc>) -> Result<(), AppError> {
        sqlx::query(SQL_MARK_MEDIA_REVOKED)
            .bind(media_id)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(())
    }
}

fn map_insert_media_error(err: sqlx::Error) -> AppError {
    if let sqlx::Error::Database(ref db_err) = err
        && db_err.code().as_deref() == Some("23505")
    {
        return AppError::Conflict {
            message: "duplicate media idempotency key".to_owned(),
        };
    }
    map_sqlx_error(err)
}

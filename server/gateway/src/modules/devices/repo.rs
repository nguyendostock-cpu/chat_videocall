//! `PostgreSQL` persistence repository for `/api/v1/devices/*` (`US-002`, `US-021`).

use std::fmt;

use async_trait::async_trait;
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;

use super::types::DeviceRow;

const SQL_LIST_ACTIVE_DEVICES: &str = "\
SELECT id, device_name, platform, app_version, last_seen_at
FROM user_devices
WHERE user_id = $1 AND revoked_at IS NULL
ORDER BY last_seen_at DESC";

const SQL_UPDATE_PUSH_TOKENS: &str = "\
UPDATE user_devices
SET push_token = COALESCE($3, push_token),
    voip_push_token = COALESCE($4, voip_push_token),
    last_seen_at = NOW()
WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL";

const SQL_REVOKE_USER_DEVICE: &str = "\
UPDATE user_devices
SET revoked_at = NOW(),
    refresh_token_hash = NULL,
    session_ver = session_ver + 1
WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL
RETURNING session_ver - 1";

const SQL_INSERT_REVOKED_EVENT: &str = "\
INSERT INTO revoked_device_events (
    device_id, user_id, revoked_session_ver, reason, expires_at
) VALUES ($1, $2, $3, $4, NOW() + INTERVAL '15 minutes')";

/// Storage abstraction for device management routes.
#[async_trait]
pub trait DevicesRepository: Send + Sync + fmt::Debug {
    /// Lists all active (non-revoked) devices belonging to `user_id`.
    async fn list_active_devices(&self, user_id: Uuid) -> Result<Vec<DeviceRow>, AppError>;

    /// Updates push / `VoIP` push tokens for the caller's active device.
    async fn update_push_tokens(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        push_token: Option<&str>,
        voip_push_token: Option<&str>,
    ) -> Result<bool, AppError>;

    /// Atomically revokes `target_device_id` owned by `user_id`, inserts `revoked_device_events`,
    /// and returns `Some(revoked_session_ver)` or `None` if not found / already revoked.
    async fn revoke_device(
        &self,
        user_id: Uuid,
        target_device_id: Uuid,
        reason: &str,
    ) -> Result<Option<u32>, AppError>;
}

/// PostgreSQL-backed [`DevicesRepository`] using runtime `sqlx::query` / `sqlx::query_as`.
#[derive(Debug, Clone)]
pub struct PgDevicesRepository {
    pool: PgPool,
}

impl PgDevicesRepository {
    /// Creates a new `PostgreSQL` device repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl DevicesRepository for PgDevicesRepository {
    async fn list_active_devices(&self, user_id: Uuid) -> Result<Vec<DeviceRow>, AppError> {
        sqlx::query_as::<_, DeviceRow>(SQL_LIST_ACTIVE_DEVICES)
            .bind(user_id)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn update_push_tokens(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        push_token: Option<&str>,
        voip_push_token: Option<&str>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(SQL_UPDATE_PUSH_TOKENS)
            .bind(device_id)
            .bind(user_id)
            .bind(push_token)
            .bind(voip_push_token)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(result.rows_affected() > 0)
    }

    async fn revoke_device(
        &self,
        user_id: Uuid,
        target_device_id: Uuid,
        reason: &str,
    ) -> Result<Option<u32>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let old_ver: Option<(i32,)> = sqlx::query_as(SQL_REVOKE_USER_DEVICE)
            .bind(target_device_id)
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let Some((revoked_sver_i32,)) = old_ver else {
            tx.rollback()
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
            return Ok(None);
        };

        sqlx::query(SQL_INSERT_REVOKED_EVENT)
            .bind(target_device_id)
            .bind(user_id)
            .bind(revoked_sver_i32)
            .bind(reason)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(Some(u32::try_from(revoked_sver_i32).unwrap_or(1)))
    }
}

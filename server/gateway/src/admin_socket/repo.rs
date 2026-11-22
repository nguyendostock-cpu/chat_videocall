//! `PostgreSQL` persistence repository for local admin socket commands (`US-042`).

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;

use super::types::AdminRevokedDevice;

const SQL_KICK_USER_DEVICES: &str = "\
UPDATE user_devices
SET revoked_at = $2,
    refresh_token_hash = NULL,
    session_ver = session_ver + 1
WHERE user_id = $1 AND revoked_at IS NULL
RETURNING id, session_ver - 1";

const SQL_REVOKE_SINGLE_DEVICE: &str = "\
UPDATE user_devices
SET revoked_at = $2,
    refresh_token_hash = NULL,
    session_ver = session_ver + 1
WHERE id = $1 AND revoked_at IS NULL
RETURNING user_id, session_ver - 1";

const SQL_INSERT_REVOKED_DEVICE_EVENT: &str = "\
INSERT INTO revoked_device_events (
    device_id, user_id, revoked_session_ver, reason, expires_at
) VALUES ($1, $2, $3, 'ADMIN_KICK', $4)";

const SQL_CHECK_ACTIVE_USER: &str = "\
SELECT id FROM users WHERE id = $1 AND status <> 'DELETED'";

const SQL_INSERT_ADMIN_RESET_TOKEN: &str = "\
INSERT INTO password_reset_tokens (id, user_id, token_hash, issued_via, expires_at)
VALUES ($1, $2, $3, 'ADMIN_CLI', $4)";

/// Persistence abstraction for admin socket operations.
#[async_trait]
pub trait AdminRepository: Send + Sync + fmt::Debug {
    /// Revokes all active devices of `user_id` with `ADMIN_KICK`.
    async fn kick_user(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Vec<AdminRevokedDevice>, AppError>;

    /// Revokes a single active `device_id` with `ADMIN_KICK`.
    async fn revoke_device(
        &self,
        device_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<AdminRevokedDevice>, AppError>;

    /// Inserts an `ADMIN_CLI` one-time password reset token hash for `user_id`.
    async fn issue_reset_password_token(
        &self,
        user_id: Uuid,
        token_hash: &[u8],
        expires_at: DateTime<Utc>,
    ) -> Result<bool, AppError>;
}

/// PostgreSQL-backed [`AdminRepository`].
#[derive(Debug, Clone)]
pub struct PgAdminRepository {
    pool: PgPool,
}

impl PgAdminRepository {
    /// Creates a new `PostgreSQL` admin repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl AdminRepository for PgAdminRepository {
    async fn kick_user(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Vec<AdminRevokedDevice>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let rows: Vec<(Uuid, i32)> = sqlx::query_as(SQL_KICK_USER_DEVICES)
            .bind(user_id)
            .bind(now)
            .fetch_all(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let expires_at = now + ChronoDuration::minutes(15);
        for (device_id, sver_i32) in &rows {
            sqlx::query(SQL_INSERT_REVOKED_DEVICE_EVENT)
                .bind(device_id)
                .bind(user_id)
                .bind(sver_i32)
                .bind(expires_at)
                .execute(&mut *tx)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
        }

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(rows
            .into_iter()
            .map(|(device_id, sver_i32)| AdminRevokedDevice {
                user_id,
                device_id,
                session_ver: u32::try_from(sver_i32).unwrap_or(1),
            })
            .collect())
    }

    async fn revoke_device(
        &self,
        device_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<AdminRevokedDevice>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let row: Option<(Uuid, i32)> = sqlx::query_as(SQL_REVOKE_SINGLE_DEVICE)
            .bind(device_id)
            .bind(now)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let Some((user_id, sver_i32)) = row else {
            return Ok(None);
        };

        sqlx::query(SQL_INSERT_REVOKED_DEVICE_EVENT)
            .bind(device_id)
            .bind(user_id)
            .bind(sver_i32)
            .bind(now + ChronoDuration::minutes(15))
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(Some(AdminRevokedDevice {
            user_id,
            device_id,
            session_ver: u32::try_from(sver_i32).unwrap_or(1),
        }))
    }

    async fn issue_reset_password_token(
        &self,
        user_id: Uuid,
        token_hash: &[u8],
        expires_at: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let user_exists: Option<(Uuid,)> = sqlx::query_as(SQL_CHECK_ACTIVE_USER)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        if user_exists.is_none() {
            return Ok(false);
        }

        sqlx::query(SQL_INSERT_ADMIN_RESET_TOKEN)
            .bind(Uuid::now_v7())
            .bind(user_id)
            .bind(token_hash)
            .bind(expires_at)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(true)
    }
}

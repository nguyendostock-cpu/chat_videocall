//! `PostgreSQL` persistence repositories for `users` and `user_devices` sessions (`WP-02`).

mod revocations_repo;
mod sessions_repo;
mod users_repo;

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::Redacted;

use super::types::{
    AuthUserDto, LoginSessionOutcome, LoginSessionParams, LoginUserRecord, RefreshTokenOutcome,
    RegisterParams, RevokedDeviceVersion,
};

/// Hook for dispatching password-reset tokens via SMTP (`CircuitBreaker`-guarded in `WP-09`).
#[async_trait]
pub trait PasswordResetNotifier: Send + Sync + fmt::Debug {
    /// Dispatches a one-time reset token without logging raw email or token values.
    async fn send_reset_token(
        &self,
        user_id: Uuid,
        email: Redacted<String>,
        reset_token: Redacted<String>,
    ) -> Result<(), AppError>;
}

/// Default no-op reset notifier used when SMTP relay is not configured.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPasswordResetNotifier;

#[async_trait]
impl PasswordResetNotifier for NoopPasswordResetNotifier {
    async fn send_reset_token(
        &self,
        _user_id: Uuid,
        _email: Redacted<String>,
        _reset_token: Redacted<String>,
    ) -> Result<(), AppError> {
        Ok(())
    }
}

/// Repository abstraction for authentication, device session rotation, and password recovery.
#[async_trait]
pub trait AuthRepository: Send + Sync + fmt::Debug {
    /// Atomically creates the user, consumes the invite if required, and registers the first device.
    async fn register_user(&self, params: RegisterParams) -> Result<AuthUserDto, AppError>;

    /// Looks up an active/suspended user by username or email (case-insensitive).
    async fn find_user_for_login(
        &self,
        identifier: &str,
    ) -> Result<Option<LoginUserRecord>, AppError>;

    /// Atomically increments `failed_login_count` and returns the updated count and lockout time.
    async fn record_failed_login(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<(i16, Option<DateTime<Utc>>), AppError>;

    /// Clears login lockout counters and inserts/updates the device session.
    async fn complete_login_session(
        &self,
        params: LoginSessionParams,
    ) -> Result<LoginSessionOutcome, AppError>;

    /// Atomically checks and rotates a refresh token hash, detecting token reuse (`SESSION_COMPROMISED`).
    async fn rotate_refresh_token(
        &self,
        device_id: Uuid,
        incoming_hash: &[u8],
        new_hash: &[u8],
        new_expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<RefreshTokenOutcome, AppError>;

    /// Revokes the caller's current device session on `POST /api/v1/auth/logout`.
    async fn logout_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<u32>, AppError>;

    /// Fetches the current Argon2id password hash for `user_id`.
    async fn get_password_hash(&self, user_id: Uuid) -> Result<Option<String>, AppError>;

    /// Updates password hash and revokes ALL OTHER active devices of `user_id`.
    async fn change_password_and_revoke_others(
        &self,
        user_id: Uuid,
        current_device_id: Uuid,
        new_password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<RevokedDeviceVersion>, AppError>;

    /// Finds an active user by email and stores a 15-minute SHA-256 reset token hash.
    async fn create_email_reset_token(
        &self,
        email: &str,
        token_hash: &[u8],
        expires_at: DateTime<Utc>,
    ) -> Result<Option<Uuid>, AppError>;

    /// Consumes a valid reset token, updates the password hash, and revokes 100% of active devices.
    async fn reset_password_with_token(
        &self,
        token_hash: &[u8],
        new_password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<(Uuid, Vec<RevokedDeviceVersion>)>, AppError>;
}

/// PostgreSQL-backed [`AuthRepository`] using runtime `sqlx::query` / `sqlx::query_as`.
#[derive(Debug, Clone)]
pub struct PgAuthRepository {
    pool: PgPool,
}

impl PgAuthRepository {
    /// Creates a new `PostgreSQL` auth repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl AuthRepository for PgAuthRepository {
    async fn register_user(&self, params: RegisterParams) -> Result<AuthUserDto, AppError> {
        users_repo::register_user(&self.pool, params).await
    }

    async fn find_user_for_login(
        &self,
        identifier: &str,
    ) -> Result<Option<LoginUserRecord>, AppError> {
        users_repo::find_user_for_login(&self.pool, identifier).await
    }

    async fn record_failed_login(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<(i16, Option<DateTime<Utc>>), AppError> {
        users_repo::record_failed_login(&self.pool, user_id, now).await
    }

    async fn complete_login_session(
        &self,
        params: LoginSessionParams,
    ) -> Result<LoginSessionOutcome, AppError> {
        sessions_repo::complete_login_session(&self.pool, params).await
    }

    async fn rotate_refresh_token(
        &self,
        device_id: Uuid,
        incoming_hash: &[u8],
        new_hash: &[u8],
        new_expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<RefreshTokenOutcome, AppError> {
        sessions_repo::rotate_refresh_token(
            &self.pool,
            device_id,
            incoming_hash,
            new_hash,
            new_expires_at,
            now,
        )
        .await
    }

    async fn logout_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<u32>, AppError> {
        revocations_repo::logout_device(&self.pool, user_id, device_id, now).await
    }

    async fn get_password_hash(&self, user_id: Uuid) -> Result<Option<String>, AppError> {
        users_repo::get_password_hash(&self.pool, user_id).await
    }

    async fn change_password_and_revoke_others(
        &self,
        user_id: Uuid,
        current_device_id: Uuid,
        new_password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<RevokedDeviceVersion>, AppError> {
        users_repo::change_password_and_revoke_others(
            &self.pool,
            user_id,
            current_device_id,
            new_password_hash,
            now,
        )
        .await
    }

    async fn create_email_reset_token(
        &self,
        email: &str,
        token_hash: &[u8],
        expires_at: DateTime<Utc>,
    ) -> Result<Option<Uuid>, AppError> {
        users_repo::create_email_reset_token(&self.pool, email, token_hash, expires_at).await
    }

    async fn reset_password_with_token(
        &self,
        token_hash: &[u8],
        new_password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<(Uuid, Vec<RevokedDeviceVersion>)>, AppError> {
        users_repo::reset_password_with_token(&self.pool, token_hash, new_password_hash, now).await
    }
}

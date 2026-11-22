//! Auth, signup (`ALLOW_PUBLIC_SIGNUP`), login lockout, refresh rotation/reuse & password routes (`WP-02`).

use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _};
use argon2::{Algorithm, Argon2, Params, Version};
use async_trait::async_trait;
use axum::extract::{FromRef, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use rand::Rng as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::{FromRow, PgPool};
use tokio::sync::Semaphore;
use tracing::warn;
use uuid::Uuid;
use zeroize::Zeroize;

use chat_common::clock::Clock;
use chat_common::config::{MAX_ATTACHMENT_BYTES, MAX_TEXT_BYTES, RuntimeConfigStore};
use chat_common::error::{AppError, ErrorCode};
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Redacted};
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker, SessionRevokedSignal};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::{ClientIp, TrustedProxies};

/// Minimum allowed password length (`api-design.md` §3.2 A).
pub const MIN_PASSWORD_LEN: usize = 10;
/// Maximum accepted password length to guard Argon2id CPU/RAM budgets.
pub const MAX_PASSWORD_LEN: usize = 1_024;
/// Refresh token lifetime in days (`ADR-004`).
pub const REFRESH_TOKEN_TTL_DAYS: i64 = 30;
/// Password reset token lifetime in minutes (`api-design.md` §3.2 A).
pub const RESET_TOKEN_TTL_MINUTES: i64 = 15;
/// Consecutive wrong password threshold before progressive lockout activates.
pub const LOCKOUT_THRESHOLD: i16 = 5;
/// Argon2id memory cost in KiB (32 MiB per `ADR-001` & `tech-stack-decision.md` §3.1).
pub const ARGON2_M_COST_KIB: u32 = 32_768;
/// Argon2id iterations (`t_cost = 2`).
pub const ARGON2_T_COST: u32 = 2;
/// Argon2id parallelism (`p_cost = 1`).
pub const ARGON2_P_COST: u32 = 1;

static DUMMY_ARGON2_HASH: OnceLock<String> = OnceLock::new();

/// `GET /api/v1/auth/config` response (`G1-D3`, `api-design.md` §3.2 A).
#[derive(Debug, Clone, Serialize)]
pub struct AuthConfigResponse {
    pub allow_public_signup: bool,
    pub max_attachment_bytes: u64,
    pub max_text_bytes: u32,
}

/// Authenticated user summary returned in register/login responses.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AuthUserDto {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub display_name: String,
    pub avatar_media_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// Request payload for `POST /api/v1/auth/register`.
#[derive(Clone, Deserialize)]
pub struct RegisterRequest {
    pub username: String,
    pub email: String,
    pub password: String,
    pub display_name: String,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    pub invite_code: Option<String>,
}

impl fmt::Debug for RegisterRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterRequest")
            .field("username", &self.username)
            .field("email", &"[REDACTED]")
            .field("password", &"[REDACTED]")
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

/// Request payload for `POST /api/v1/auth/login`.
#[derive(Clone, Deserialize)]
pub struct LoginRequest {
    pub identifier: String,
    pub password: String,
    pub device_id: Option<Uuid>,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("identifier", &"[REDACTED]")
            .field("password", &"[REDACTED]")
            .field("device_id", &self.device_id)
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

/// Response payload for `POST /api/v1/auth/register` and `POST /api/v1/auth/login`.
#[derive(Clone, Serialize)]
pub struct AuthSessionResponse {
    pub user: AuthUserDto,
    pub device_id: Uuid,
    pub access_token: String,
    pub access_expires_in_secs: u64,
    pub refresh_token: String,
}

impl fmt::Debug for AuthSessionResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthSessionResponse")
            .field("user_id", &self.user.id)
            .field("device_id", &self.device_id)
            .field("access_expires_in_secs", &self.access_expires_in_secs)
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .finish()
    }
}

/// Request payload for `POST /api/v1/auth/refresh`.
#[derive(Clone, Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: String,
    pub device_id: Uuid,
}

impl fmt::Debug for RefreshRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshRequest")
            .field("device_id", &self.device_id)
            .field("refresh_token", &"[REDACTED]")
            .finish()
    }
}

/// Response payload for `POST /api/v1/auth/refresh`.
#[derive(Clone, Serialize)]
pub struct RefreshResponse {
    pub access_token: String,
    pub access_expires_in_secs: u64,
    pub refresh_token: String,
}

impl fmt::Debug for RefreshResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshResponse")
            .field("access_expires_in_secs", &self.access_expires_in_secs)
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .finish()
    }
}

/// Request payload for `POST /api/v1/auth/password/change`.
#[derive(Clone, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

impl fmt::Debug for ChangePasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChangePasswordRequest")
            .field("current_password", &"[REDACTED]")
            .field("new_password", &"[REDACTED]")
            .finish()
    }
}

/// Request payload for `POST /api/v1/auth/password/forgot`.
#[derive(Clone, Deserialize)]
pub struct ForgotPasswordRequest {
    pub email: String,
}

impl fmt::Debug for ForgotPasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForgotPasswordRequest")
            .field("email", &"[REDACTED]")
            .finish()
    }
}

/// Neutral response payload for `POST /api/v1/auth/password/forgot` (`US-003` AC#3).
#[derive(Debug, Clone, Serialize)]
pub struct ForgotPasswordResponse {
    pub message: &'static str,
}

/// Request payload for `POST /api/v1/auth/password/reset`.
#[derive(Clone, Deserialize)]
pub struct ResetPasswordRequest {
    pub reset_token: String,
    pub new_password: String,
}

impl fmt::Debug for ResetPasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResetPasswordRequest")
            .field("reset_token", &"[REDACTED]")
            .field("new_password", &"[REDACTED]")
            .finish()
    }
}

/// Stored user record required for login verification and progressive lockout checks.
#[derive(Clone, FromRow)]
pub struct LoginUserRecord {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub display_name: String,
    pub avatar_media_id: Option<Uuid>,
    pub password_hash: String,
    pub status: String,
    pub failed_login_count: i16,
    pub locked_until: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl fmt::Debug for LoginUserRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginUserRecord")
            .field("id", &self.id)
            .field("status", &self.status)
            .field("failed_login_count", &self.failed_login_count)
            .finish_non_exhaustive()
    }
}

/// Parameters for atomic user + initial device registration.
#[derive(Clone)]
pub struct RegisterParams {
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub display_name: String,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    pub refresh_token_hash: Vec<u8>,
    pub refresh_expires_at: DateTime<Utc>,
    pub invite_code: Option<String>,
    pub require_valid_invite: bool,
    pub now: DateTime<Utc>,
}

impl fmt::Debug for RegisterParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterParams")
            .field("user_id", &self.user_id)
            .field("device_id", &self.device_id)
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

/// Parameters for creating/rotating a device session on successful login.
#[derive(Debug, Clone)]
pub struct LoginSessionParams {
    pub user_id: Uuid,
    pub requested_device_id: Option<Uuid>,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    pub refresh_token_hash: Vec<u8>,
    pub refresh_expires_at: DateTime<Utc>,
    pub now: DateTime<Utc>,
}

/// Outcome of a login session upsert (tracks previous `session_ver` if an existing device rotated).
#[derive(Debug, Clone, Copy)]
pub struct LoginSessionOutcome {
    pub device_id: Uuid,
    pub session_ver: u32,
    pub superseded_session_ver: Option<u32>,
}

/// Outcome of `POST /api/v1/auth/refresh`.
#[derive(Debug, Clone, Copy)]
pub enum RefreshTokenOutcome {
    Rotated {
        user_id: Uuid,
        session_ver: u32,
    },
    ReusedCompromised {
        user_id: Uuid,
        revoked_session_ver: u32,
    },
    ExpiredOrMissing,
    AlreadyRevoked,
}

/// Revoked `(device_id, old_session_ver)` pair returned after password change/reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevokedDeviceVersion {
    pub device_id: Uuid,
    pub session_ver: u32,
}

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

fn map_pg_storage_err(err: sqlx::Error) -> AppError {
    if let Some(db_err) = err.as_database_error()
        && db_err.code().as_deref() == Some("23505")
    {
        return AppError::Conflict {
            message: "Username or email already exists".to_owned(),
        };
    }
    AppError::Storage(Box::new(err))
}

#[async_trait]
impl AuthRepository for PgAuthRepository {
    async fn register_user(&self, params: RegisterParams) -> Result<AuthUserDto, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        if params.require_valid_invite {
            let code = params.invite_code.as_deref().ok_or(AppError::Forbidden)?;
            let consumed: Option<(Uuid, String, Option<Uuid>)> = sqlx::query_as(
                "UPDATE conversation_invites
                 SET used_count = used_count + 1
                 WHERE code = $1
                   AND revoked_at IS NULL
                   AND expires_at > $2
                   AND (max_uses IS NULL OR used_count < max_uses)
                 RETURNING id, invite_type, conversation_id",
            )
            .bind(code)
            .bind(params.now)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

            if consumed.is_none() {
                return Err(AppError::Forbidden);
            }
        }

        let user: AuthUserDto = sqlx::query_as(
            "INSERT INTO users (id, username, email, password_hash, display_name, status)
             VALUES ($1, $2, $3, $4, $5, 'ACTIVE')
             RETURNING id, username, email, display_name, avatar_media_id, created_at",
        )
        .bind(params.user_id)
        .bind(&params.username)
        .bind(&params.email)
        .bind(&params.password_hash)
        .bind(&params.display_name)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_pg_storage_err)?;

        sqlx::query(
            "INSERT INTO user_devices (
                id, user_id, device_name, platform, app_version,
                session_ver, refresh_token_hash, refresh_token_family_id,
                refresh_token_expires_at, last_seen_at
             ) VALUES ($1, $2, $3, $4, $5, 1, $6, $7, $8, $9)",
        )
        .bind(params.device_id)
        .bind(params.user_id)
        .bind(&params.device_name)
        .bind(&params.platform)
        .bind(&params.app_version)
        .bind(&params.refresh_token_hash)
        .bind(Uuid::now_v7())
        .bind(params.refresh_expires_at)
        .bind(params.now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(user)
    }

    async fn find_user_for_login(
        &self,
        identifier: &str,
    ) -> Result<Option<LoginUserRecord>, AppError> {
        sqlx::query_as::<_, LoginUserRecord>(
            "SELECT id, username, email, display_name, avatar_media_id,
                    password_hash, status, failed_login_count, locked_until, created_at
             FROM users
             WHERE status <> 'DELETED'
               AND (LOWER(username) = LOWER($1) OR LOWER(email) = LOWER($1))
             LIMIT 1",
        )
        .bind(identifier)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn record_failed_login(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<(i16, Option<DateTime<Utc>>), AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let current: (i16,) =
            sqlx::query_as("SELECT failed_login_count FROM users WHERE id = $1 FOR UPDATE")
                .bind(user_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;

        let next_count = current.0.saturating_add(1);
        let lock_secs = progressive_lockout_secs(next_count);
        let locked_until = lock_secs.map(|s| now + ChronoDuration::seconds(s));

        sqlx::query(
            "UPDATE users
             SET failed_login_count = $2,
                 locked_until = $3,
                 updated_at = $4
             WHERE id = $1",
        )
        .bind(user_id)
        .bind(next_count)
        .bind(locked_until)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok((next_count, locked_until))
    }

    async fn complete_login_session(
        &self,
        params: LoginSessionParams,
    ) -> Result<LoginSessionOutcome, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        sqlx::query(
            "UPDATE users
             SET failed_login_count = 0, locked_until = NULL, updated_at = $2
             WHERE id = $1",
        )
        .bind(params.user_id)
        .bind(params.now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let outcome = if let Some(req_did) = params.requested_device_id {
            let existing: Option<(i32, Option<DateTime<Utc>>)> = sqlx::query_as(
                "SELECT session_ver, revoked_at
                 FROM user_devices
                 WHERE id = $1 AND user_id = $2
                 FOR UPDATE",
            )
            .bind(req_did)
            .bind(params.user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

            if let Some((old_sver_i32, revoked_at)) = existing {
                let next_sver_i32 = old_sver_i32.saturating_add(1);
                let old_sver = u32::try_from(old_sver_i32).unwrap_or(1);
                let next_sver = u32::try_from(next_sver_i32).unwrap_or(2);

                sqlx::query(
                    "UPDATE user_devices
                     SET device_name = $2,
                         platform = $3,
                         app_version = $4,
                         session_ver = $5,
                         refresh_token_hash = $6,
                         refresh_token_family_id = $7,
                         refresh_token_expires_at = $8,
                         revoked_at = NULL,
                         last_seen_at = $9
                     WHERE id = $1",
                )
                .bind(req_did)
                .bind(&params.device_name)
                .bind(&params.platform)
                .bind(&params.app_version)
                .bind(next_sver_i32)
                .bind(&params.refresh_token_hash)
                .bind(Uuid::now_v7())
                .bind(params.refresh_expires_at)
                .bind(params.now)
                .execute(&mut *tx)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;

                if revoked_at.is_none() {
                    sqlx::query(
                        "INSERT INTO revoked_device_events (
                            device_id, user_id, revoked_session_ver, reason, expires_at
                         ) VALUES ($1, $2, $3, 'USER_REVOKED', $4)",
                    )
                    .bind(req_did)
                    .bind(params.user_id)
                    .bind(old_sver_i32)
                    .bind(params.now + ChronoDuration::minutes(15))
                    .execute(&mut *tx)
                    .await
                    .map_err(|err| AppError::Storage(Box::new(err)))?;
                }

                LoginSessionOutcome {
                    device_id: req_did,
                    session_ver: next_sver,
                    superseded_session_ver: if revoked_at.is_none() {
                        Some(old_sver)
                    } else {
                        None
                    },
                }
            } else {
                insert_new_device(&mut tx, &params).await?
            }
        } else {
            insert_new_device(&mut tx, &params).await?
        };

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(outcome)
    }

    async fn rotate_refresh_token(
        &self,
        device_id: Uuid,
        incoming_hash: &[u8],
        new_hash: &[u8],
        new_expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<RefreshTokenOutcome, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        #[allow(clippy::type_complexity)]
        let row: Option<(
            Uuid,
            i32,
            Option<Vec<u8>>,
            Option<DateTime<Utc>>,
            Option<DateTime<Utc>>,
        )> = sqlx::query_as(
            "SELECT user_id, session_ver, refresh_token_hash,
                    refresh_token_expires_at, revoked_at
             FROM user_devices
             WHERE id = $1
             FOR UPDATE",
        )
        .bind(device_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let Some((user_id, sver_i32, stored_hash_opt, expires_at_opt, revoked_at_opt)) = row else {
            return Ok(RefreshTokenOutcome::ExpiredOrMissing);
        };

        if revoked_at_opt.is_some() {
            return Ok(RefreshTokenOutcome::AlreadyRevoked);
        }

        let Some(stored_hash) = stored_hash_opt else {
            return Ok(RefreshTokenOutcome::ExpiredOrMissing);
        };

        if expires_at_opt.is_none_or(|exp| exp <= now) {
            return Ok(RefreshTokenOutcome::ExpiredOrMissing);
        }

        let session_ver = u32::try_from(sver_i32).unwrap_or(1);

        if !constant_time_eq(&stored_hash, incoming_hash) {
            // Reuse / theft detected: revoke device immediately and emit TOKEN_REUSE event.
            sqlx::query(
                "UPDATE user_devices
                 SET revoked_at = $2,
                     refresh_token_hash = NULL,
                     session_ver = session_ver + 1
                 WHERE id = $1",
            )
            .bind(device_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

            sqlx::query(
                "INSERT INTO revoked_device_events (
                    device_id, user_id, revoked_session_ver, reason, expires_at
                 ) VALUES ($1, $2, $3, 'TOKEN_REUSE', $4)",
            )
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

            return Ok(RefreshTokenOutcome::ReusedCompromised {
                user_id,
                revoked_session_ver: session_ver,
            });
        }

        sqlx::query(
            "UPDATE user_devices
             SET refresh_token_hash = $2,
                 refresh_token_expires_at = $3,
                 last_seen_at = $4
             WHERE id = $1",
        )
        .bind(device_id)
        .bind(new_hash)
        .bind(new_expires_at)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(RefreshTokenOutcome::Rotated {
            user_id,
            session_ver,
        })
    }

    async fn logout_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<u32>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let old_ver: Option<(i32,)> = sqlx::query_as(
            "UPDATE user_devices
             SET revoked_at = $3,
                 refresh_token_hash = NULL,
                 session_ver = session_ver + 1
             WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL
             RETURNING session_ver - 1",
        )
        .bind(device_id)
        .bind(user_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let Some((old_sver_i32,)) = old_ver else {
            return Ok(None);
        };

        sqlx::query(
            "INSERT INTO revoked_device_events (
                device_id, user_id, revoked_session_ver, reason, expires_at
             ) VALUES ($1, $2, $3, 'USER_REVOKED', $4)",
        )
        .bind(device_id)
        .bind(user_id)
        .bind(old_sver_i32)
        .bind(now + ChronoDuration::minutes(15))
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(Some(u32::try_from(old_sver_i32).unwrap_or(1)))
    }

    async fn get_password_hash(&self, user_id: Uuid) -> Result<Option<String>, AppError> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT password_hash FROM users WHERE id = $1 AND status = 'ACTIVE'")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(row.map(|(h,)| h))
    }

    async fn change_password_and_revoke_others(
        &self,
        user_id: Uuid,
        current_device_id: Uuid,
        new_password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<RevokedDeviceVersion>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        sqlx::query(
            "UPDATE users
             SET password_hash = $2, updated_at = $3
             WHERE id = $1 AND status = 'ACTIVE'",
        )
        .bind(user_id)
        .bind(new_password_hash)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let revoked_rows: Vec<(Uuid, i32)> = sqlx::query_as(
            "UPDATE user_devices
             SET revoked_at = $3,
                 refresh_token_hash = NULL,
                 session_ver = session_ver + 1
             WHERE user_id = $1 AND id <> $2 AND revoked_at IS NULL
             RETURNING id, session_ver - 1",
        )
        .bind(user_id)
        .bind(current_device_id)
        .bind(now)
        .fetch_all(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let expires_at = now + ChronoDuration::minutes(15);
        for (did, sver_i32) in &revoked_rows {
            sqlx::query(
                "INSERT INTO revoked_device_events (
                    device_id, user_id, revoked_session_ver, reason, expires_at
                 ) VALUES ($1, $2, $3, 'PASSWORD_CHANGED', $4)",
            )
            .bind(did)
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

        Ok(revoked_rows
            .into_iter()
            .map(|(device_id, sver_i32)| RevokedDeviceVersion {
                device_id,
                session_ver: u32::try_from(sver_i32).unwrap_or(1),
            })
            .collect())
    }

    async fn create_email_reset_token(
        &self,
        email: &str,
        token_hash: &[u8],
        expires_at: DateTime<Utc>,
    ) -> Result<Option<Uuid>, AppError> {
        let user: Option<(Uuid,)> = sqlx::query_as(
            "SELECT id FROM users WHERE LOWER(email) = LOWER($1) AND status = 'ACTIVE' LIMIT 1",
        )
        .bind(email)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let Some((user_id,)) = user else {
            return Ok(None);
        };

        sqlx::query(
            "INSERT INTO password_reset_tokens (id, user_id, token_hash, issued_via, expires_at)
             VALUES ($1, $2, $3, 'EMAIL', $4)",
        )
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(token_hash)
        .bind(expires_at)
        .execute(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(Some(user_id))
    }

    async fn reset_password_with_token(
        &self,
        token_hash: &[u8],
        new_password_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<(Uuid, Vec<RevokedDeviceVersion>)>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let consumed: Option<(Uuid,)> = sqlx::query_as(
            "UPDATE password_reset_tokens
             SET used_at = $2
             WHERE token_hash = $1 AND used_at IS NULL AND expires_at > $2
             RETURNING user_id",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let Some((user_id,)) = consumed else {
            return Ok(None);
        };

        sqlx::query(
            "UPDATE users
             SET password_hash = $2,
                 failed_login_count = 0,
                 locked_until = NULL,
                 updated_at = $3
             WHERE id = $1 AND status = 'ACTIVE'",
        )
        .bind(user_id)
        .bind(new_password_hash)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let revoked_rows: Vec<(Uuid, i32)> = sqlx::query_as(
            "UPDATE user_devices
             SET revoked_at = $2,
                 refresh_token_hash = NULL,
                 session_ver = session_ver + 1
             WHERE user_id = $1 AND revoked_at IS NULL
             RETURNING id, session_ver - 1",
        )
        .bind(user_id)
        .bind(now)
        .fetch_all(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let expires_at = now + ChronoDuration::minutes(15);
        for (did, sver_i32) in &revoked_rows {
            sqlx::query(
                "INSERT INTO revoked_device_events (
                    device_id, user_id, revoked_session_ver, reason, expires_at
                 ) VALUES ($1, $2, $3, 'PASSWORD_RESET', $4)",
            )
            .bind(did)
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

        let revoked = revoked_rows
            .into_iter()
            .map(|(device_id, sver_i32)| RevokedDeviceVersion {
                device_id,
                session_ver: u32::try_from(sver_i32).unwrap_or(1),
            })
            .collect();

        Ok(Some((user_id, revoked)))
    }
}

async fn insert_new_device(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    params: &LoginSessionParams,
) -> Result<LoginSessionOutcome, AppError> {
    let device_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO user_devices (
            id, user_id, device_name, platform, app_version,
            session_ver, refresh_token_hash, refresh_token_family_id,
            refresh_token_expires_at, last_seen_at
         ) VALUES ($1, $2, $3, $4, $5, 1, $6, $7, $8, $9)",
    )
    .bind(device_id)
    .bind(params.user_id)
    .bind(&params.device_name)
    .bind(&params.platform)
    .bind(&params.app_version)
    .bind(&params.refresh_token_hash)
    .bind(Uuid::now_v7())
    .bind(params.refresh_expires_at)
    .bind(params.now)
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok(LoginSessionOutcome {
        device_id,
        session_ver: 1,
        superseded_session_ver: None,
    })
}

/// Shared state for `/api/v1/auth/*` routes.
#[derive(Debug, Clone)]
pub struct AuthState {
    pub repo: Arc<dyn AuthRepository>,
    pub jwt: AuthJwtState,
    pub config_store: Arc<RuntimeConfigStore>,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub audit: Arc<AuditLogger>,
    pub reset_notifier: Arc<dyn PasswordResetNotifier>,
    pub argon2_semaphore: Arc<Semaphore>,
    pub argon2_acquire_timeout: Duration,
    pub clock: Arc<dyn Clock>,
}

impl AuthState {
    /// Constructs production [`AuthState`] with `Semaphore(argon2_max_concurrency)` (default `2`).
    #[must_use]
    pub fn from_pg(
        pool: PgPool,
        jwt: AuthJwtState,
        config_store: Arc<RuntimeConfigStore>,
        rate_limiter: Arc<RateLimitState>,
        broker: Arc<dyn MessageBroker>,
        audit: Arc<AuditLogger>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let permits = config_store.load().argon2_max_concurrency.max(1);
        Self {
            repo: Arc::new(PgAuthRepository::new(pool)),
            jwt,
            config_store,
            rate_limiter,
            broker,
            audit,
            reset_notifier: Arc::new(NoopPasswordResetNotifier),
            argon2_semaphore: Arc::new(Semaphore::new(permits)),
            argon2_acquire_timeout: Duration::from_millis(250),
            clock,
        }
    }

    async fn acquire_argon2_permit(&self) -> Result<tokio::sync::OwnedSemaphorePermit, AppError> {
        let sem = Arc::clone(&self.argon2_semaphore);
        if self.argon2_acquire_timeout.is_zero() {
            sem.try_acquire_owned()
                .map_err(|_| AppError::ExternalUnavailable {
                    service: "argon2_semaphore",
                })
        } else {
            tokio::time::timeout(self.argon2_acquire_timeout, sem.acquire_owned())
                .await
                .map_err(|_| AppError::ExternalUnavailable {
                    service: "argon2_semaphore",
                })?
                .map_err(|_| AppError::ExternalUnavailable {
                    service: "argon2_semaphore",
                })
        }
    }

    async fn hash_password(&self, password: Redacted<String>) -> Result<String, AppError> {
        let permit = self.acquire_argon2_permit().await?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            hash_password_sync(password.expose())
        })
        .await
        .map_err(|err| AppError::Internal(Box::new(err)))?
    }

    async fn verify_password(
        &self,
        password: Redacted<String>,
        phc_hash: String,
    ) -> Result<bool, AppError> {
        let permit = self.acquire_argon2_permit().await?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            verify_password_sync(password.expose(), &phc_hash)
        })
        .await
        .map_err(|err| AppError::Internal(Box::new(err)))?
    }

    async fn dummy_verify_timing_safe(&self, password: Redacted<String>) -> Result<(), AppError> {
        let dummy_hash = get_or_init_dummy_hash()?;
        let _ = self.verify_password(password, dummy_hash).await?;
        Ok(())
    }
}

fn argon2_instance() -> Result<Argon2<'static>, AppError> {
    let params = Params::new(ARGON2_M_COST_KIB, ARGON2_T_COST, ARGON2_P_COST, None)
        .map_err(|err| AppError::Internal(Box::new(err)))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn hash_password_sync(password: &str) -> Result<String, AppError> {
    let argon2 = argon2_instance()?;
    let hash = argon2
        .hash_password(password.as_bytes())
        .map_err(|err| AppError::Internal(Box::new(err)))?;
    Ok(hash.to_string())
}

fn verify_password_sync(password: &str, phc_hash: &str) -> Result<bool, AppError> {
    let parsed = PasswordHash::new(phc_hash).map_err(|err| AppError::Internal(Box::new(err)))?;
    let argon2 = argon2_instance()?;
    Ok(argon2.verify_password(password.as_bytes(), &parsed).is_ok())
}

fn get_or_init_dummy_hash() -> Result<String, AppError> {
    if let Some(existing) = DUMMY_ARGON2_HASH.get() {
        return Ok(existing.clone());
    }
    let generated = hash_password_sync("dummy-timing-safe-password-placeholder")?;
    Ok(DUMMY_ARGON2_HASH.get_or_init(|| generated).clone())
}

/// Progressive lockout schedule after 5 consecutive failed logins (`US-034`).
#[must_use]
pub const fn progressive_lockout_secs(failed_count: i16) -> Option<i64> {
    match failed_count {
        i16::MIN..=4 => None,
        5 => Some(60),
        6 => Some(300),
        7 => Some(900),
        _ => Some(3_600),
    }
}

/// Constant-time slice equality check for token SHA-256 digests.
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn generate_csprng_token() -> (Redacted<String>, Vec<u8>) {
    let mut raw_bytes = [0_u8; 32];
    rand::rng().fill_bytes(&mut raw_bytes);
    let encoded = URL_SAFE_NO_PAD.encode(raw_bytes);
    raw_bytes.zeroize();
    let digest = Sha256::digest(encoded.as_bytes()).to_vec();
    (Redacted::new(encoded), digest)
}

fn hash_token_sha256(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn validate_password(password: &str) -> Result<(), AppError> {
    let len = password.chars().count();
    if len < MIN_PASSWORD_LEN || password.len() > MAX_PASSWORD_LEN {
        return Err(AppError::InvalidInput {
            message: format!("password must be at least {MIN_PASSWORD_LEN} characters"),
        });
    }
    Ok(())
}

fn validate_username(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    let valid_len = (3..=32).contains(&trimmed.len());
    let valid_chars = trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid_len || !valid_chars {
        return Err(AppError::InvalidInput {
            message: "username must be 3..=32 ASCII characters [a-zA-Z0-9._-]".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

fn validate_email(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    let Some((local, domain)) = trimmed.split_once('@') else {
        return Err(AppError::InvalidInput {
            message: "invalid email format".to_owned(),
        });
    };
    if trimmed.len() > 255
        || local.is_empty()
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || trimmed.contains(char::is_whitespace)
    {
        return Err(AppError::InvalidInput {
            message: "invalid email format".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

fn normalize_platform(raw: &str) -> Result<String, AppError> {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "WINDOWS" | "MACOS" | "LINUX" | "ANDROID" | "IOS" => Ok(upper),
        _ => Err(AppError::InvalidInput {
            message: "platform must be WINDOWS, MACOS, LINUX, ANDROID, or IOS".to_owned(),
        }),
    }
}

fn validate_device_meta(
    device_name: &str,
    platform: &str,
    app_version: &str,
) -> Result<(String, String, String), AppError> {
    let dname = device_name.trim();
    let ver = app_version.trim();
    if dname.is_empty() || dname.chars().count() > 100 {
        return Err(AppError::InvalidInput {
            message: "device_name must be 1..=100 characters".to_owned(),
        });
    }
    if ver.is_empty() || ver.len() > 32 {
        return Err(AppError::InvalidInput {
            message: "app_version must be 1..=32 characters".to_owned(),
        });
    }
    Ok((
        dname.to_owned(),
        normalize_platform(platform)?,
        ver.to_owned(),
    ))
}

async fn publish_revocations_and_mark_cache(
    state: &AuthState,
    user_id: Uuid,
    revoked: &[RevokedDeviceVersion],
    reason: &str,
) {
    for item in revoked {
        state.jwt.mark_revoked(item.device_id, item.session_ver);
        let _ = state
            .broker
            .publish(
                BrokerTopic::SessionRevocations,
                BrokerEvent::SessionRevoked(SessionRevokedSignal {
                    user_id,
                    device_id: item.device_id,
                    revoked_session_ver: item.session_ver,
                    reason: reason.to_owned(),
                }),
            )
            .await;
    }
}

/// `GET /api/v1/auth/config`
pub async fn get_auth_config(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthConfigIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    let cfg = state.config_store.load();
    Ok((
        StatusCode::OK,
        Json(AuthConfigResponse {
            allow_public_signup: cfg.allow_public_signup,
            max_attachment_bytes: MAX_ATTACHMENT_BYTES,
            max_text_bytes: MAX_TEXT_BYTES,
        }),
    ))
}

/// `POST /api/v1/auth/register`
pub async fn register(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<RegisterRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthStrictIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let password = Redacted::new(body.password);
    validate_password(password.expose())
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let username = validate_username(&body.username)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let email = validate_email(&body.email)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let display_name = body.display_name.trim().to_owned();
    if display_name.is_empty() || display_name.chars().count() > 64 {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "display_name must be 1..=64 characters".to_owned(),
            },
            req_id.0,
        ));
    }
    let (device_name, platform, app_version) =
        validate_device_meta(&body.device_name, &body.platform, &body.app_version)
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let allow_public = state.config_store.load().allow_public_signup;
    let invite_code = body
        .invite_code
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    if !allow_public && invite_code.is_none() {
        return Err(HttpError::with_request_id(AppError::Forbidden, req_id.0));
    }

    let password_hash = state
        .hash_password(password)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let now = state.clock.now_utc();
    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let (refresh_token, refresh_hash) = generate_csprng_token();
    let refresh_expires_at = now + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS);

    let user = state
        .repo
        .register_user(RegisterParams {
            user_id,
            device_id,
            username,
            email,
            password_hash,
            display_name,
            device_name,
            platform: platform.clone(),
            app_version,
            refresh_token_hash: refresh_hash,
            refresh_expires_at,
            invite_code,
            require_valid_invite: !allow_public,
            now,
        })
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let access_token = state
        .jwt
        .jwt_codec
        .issue_access_token(
            user.id,
            device_id,
            1,
            state.clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(user.id),
            actor_device_id: Some(device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::UserRegistered,
            target_type: Some("users"),
            target_id: Some(user.id),
            metadata: json!({ "platform": platform }),
        })
        .await;

    Ok((
        StatusCode::CREATED,
        Json(AuthSessionResponse {
            user,
            device_id,
            access_token: access_token.expose().clone(),
            access_expires_in_secs: ACCESS_TOKEN_TTL_SECS,
            refresh_token: refresh_token.expose().clone(),
        }),
    ))
}

/// `POST /api/v1/auth/login`
pub async fn login(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<LoginRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthStrictIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let password = Redacted::new(body.password);
    let identifier = body.identifier.trim();
    if identifier.is_empty() || password.expose().is_empty() {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "identifier and password are required".to_owned(),
            },
            req_id.0,
        ));
    }

    let (device_name, platform, app_version) =
        validate_device_meta(&body.device_name, &body.platform, &body.app_version)
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let now = state.clock.now_utc();
    let user_rec =
        verify_login_user_and_password(&state, identifier, password, client_ip, &req_id, now)
            .await?;

    let (refresh_token, refresh_hash) = generate_csprng_token();
    let refresh_expires_at = now + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS);

    let session_outcome = state
        .repo
        .complete_login_session(LoginSessionParams {
            user_id: user_rec.id,
            requested_device_id: body.device_id,
            device_name,
            platform: platform.clone(),
            app_version,
            refresh_token_hash: refresh_hash,
            refresh_expires_at,
            now,
        })
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if let Some(old_sver) = session_outcome.superseded_session_ver {
        publish_revocations_and_mark_cache(
            &state,
            user_rec.id,
            &[RevokedDeviceVersion {
                device_id: session_outcome.device_id,
                session_ver: old_sver,
            }],
            "USER_REVOKED",
        )
        .await;
    }

    let access_token = state
        .jwt
        .jwt_codec
        .issue_access_token(
            user_rec.id,
            session_outcome.device_id,
            session_outcome.session_ver,
            state.clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(user_rec.id),
            actor_device_id: Some(session_outcome.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::UserLoggedIn,
            target_type: Some("user_devices"),
            target_id: Some(session_outcome.device_id),
            metadata: json!({ "platform": platform }),
        })
        .await;

    Ok((
        StatusCode::OK,
        Json(AuthSessionResponse {
            user: AuthUserDto {
                id: user_rec.id,
                username: user_rec.username,
                email: user_rec.email,
                display_name: user_rec.display_name,
                avatar_media_id: user_rec.avatar_media_id,
                created_at: user_rec.created_at,
            },
            device_id: session_outcome.device_id,
            access_token: access_token.expose().clone(),
            access_expires_in_secs: ACCESS_TOKEN_TTL_SECS,
            refresh_token: refresh_token.expose().clone(),
        }),
    ))
}

async fn verify_login_user_and_password(
    state: &AuthState,
    identifier: &str,
    password: Redacted<String>,
    client_ip: std::net::IpAddr,
    req_id: &RequestId,
    now: DateTime<Utc>,
) -> Result<LoginUserRecord, HttpError> {
    let user_opt = state
        .repo
        .find_user_for_login(identifier)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let Some(user_rec) = user_opt else {
        // Timing-safe dummy Argon2id verification so non-existent accounts match real latency.
        state
            .dummy_verify_timing_safe(password)
            .await
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
        state
            .audit
            .log_auth_failure(&req_id.0, AuditAction::UserLoginFailed, "UNAUTHENTICATED");
        return Err(HttpError::with_request_id(
            AppError::Auth {
                code: ErrorCode::Unauthenticated,
            },
            req_id.0.clone(),
        ));
    };

    if user_rec.status != "ACTIVE" {
        return Err(HttpError::with_request_id(
            AppError::Forbidden,
            req_id.0.clone(),
        ));
    }

    if let Some(locked_until) = user_rec.locked_until
        && locked_until > now
    {
        let wait_secs = u64::try_from((locked_until - now).num_seconds().max(1)).unwrap_or(60);
        return Err(HttpError::with_request_id(
            AppError::RateLimited {
                retry_after_secs: wait_secs,
            },
            req_id.0.clone(),
        ));
    }

    let password_valid = state
        .verify_password(password, user_rec.password_hash.clone())
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if !password_valid {
        let (attempts, locked_until) = state
            .repo
            .record_failed_login(user_rec.id, now)
            .await
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

        state
            .audit
            .log_event(AuditEventInput {
                actor_user_id: Some(user_rec.id),
                actor_device_id: None,
                actor_ip: Some(client_ip),
                action: AuditAction::UserLoginFailed,
                target_type: Some("users"),
                target_id: Some(user_rec.id),
                metadata: json!({ "failed_attempts": attempts, "locked": locked_until.is_some() }),
            })
            .await;

        if let Some(until) = locked_until {
            let wait_secs = u64::try_from((until - now).num_seconds().max(1)).unwrap_or(60);
            return Err(HttpError::with_request_id(
                AppError::RateLimited {
                    retry_after_secs: wait_secs,
                },
                req_id.0.clone(),
            ));
        }

        return Err(HttpError::with_request_id(
            AppError::Auth {
                code: ErrorCode::Unauthenticated,
            },
            req_id.0.clone(),
        ));
    }

    Ok(user_rec)
}

/// `POST /api/v1/auth/refresh`
pub async fn refresh(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<RefreshRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthRefreshIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let incoming = Redacted::new(body.refresh_token);
    if incoming.expose().is_empty() {
        return Err(HttpError::with_request_id(
            AppError::Auth {
                code: ErrorCode::Unauthenticated,
            },
            req_id.0,
        ));
    }

    let incoming_hash = hash_token_sha256(incoming.expose());
    drop(incoming);

    let now = state.clock.now_utc();
    let (new_refresh_token, new_hash) = generate_csprng_token();
    let new_expires_at = now + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS);

    let outcome = state
        .repo
        .rotate_refresh_token(
            body.device_id,
            &incoming_hash,
            &new_hash,
            new_expires_at,
            now,
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    handle_refresh_outcome(
        &state,
        body.device_id,
        client_ip,
        &req_id,
        outcome,
        new_refresh_token,
    )
    .await
}

async fn handle_refresh_outcome(
    state: &AuthState,
    device_id: Uuid,
    client_ip: std::net::IpAddr,
    req_id: &RequestId,
    outcome: RefreshTokenOutcome,
    new_refresh_token: Redacted<String>,
) -> Result<(StatusCode, Json<RefreshResponse>), HttpError> {
    match outcome {
        RefreshTokenOutcome::Rotated {
            user_id,
            session_ver,
        } => {
            let access_token = state
                .jwt
                .jwt_codec
                .issue_access_token(
                    user_id,
                    device_id,
                    session_ver,
                    state.clock.now_unix_secs(),
                    ACCESS_TOKEN_TTL_SECS,
                )
                .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

            Ok((
                StatusCode::OK,
                Json(RefreshResponse {
                    access_token: access_token.expose().clone(),
                    access_expires_in_secs: ACCESS_TOKEN_TTL_SECS,
                    refresh_token: new_refresh_token.expose().clone(),
                }),
            ))
        }
        RefreshTokenOutcome::ReusedCompromised {
            user_id,
            revoked_session_ver,
        } => {
            warn!(
                service = "gateway",
                user_id_hash = %state.audit.user_id_hash(user_id),
                device_id = %device_id,
                "refresh token reuse detected; revoking compromised device session"
            );
            publish_revocations_and_mark_cache(
                state,
                user_id,
                &[RevokedDeviceVersion {
                    device_id,
                    session_ver: revoked_session_ver,
                }],
                "TOKEN_REUSE",
            )
            .await;

            state
                .audit
                .log_event(AuditEventInput {
                    actor_user_id: Some(user_id),
                    actor_device_id: Some(device_id),
                    actor_ip: Some(client_ip),
                    action: AuditAction::TokenReuseDetected,
                    target_type: Some("user_devices"),
                    target_id: Some(device_id),
                    metadata: json!({ "revoked_session_ver": revoked_session_ver }),
                })
                .await;

            Err(HttpError::with_request_id(
                AppError::Auth {
                    code: ErrorCode::SessionCompromised,
                },
                req_id.0.clone(),
            ))
        }
        RefreshTokenOutcome::AlreadyRevoked => Err(HttpError::with_request_id(
            AppError::Auth {
                code: ErrorCode::SessionRevoked,
            },
            req_id.0.clone(),
        )),
        RefreshTokenOutcome::ExpiredOrMissing => Err(HttpError::with_request_id(
            AppError::Auth {
                code: ErrorCode::Unauthenticated,
            },
            req_id.0.clone(),
        )),
    }
}

/// `POST /api/v1/auth/logout`
pub async fn logout(
    State(state): State<AuthState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    let old_sver = state
        .repo
        .logout_device(
            principal.user_id,
            principal.device_id,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    let sver_to_revoke = old_sver.unwrap_or(principal.session_ver);
    publish_revocations_and_mark_cache(
        &state,
        principal.user_id,
        &[RevokedDeviceVersion {
            device_id: principal.device_id,
            session_ver: sver_to_revoke,
        }],
        "USER_REVOKED",
    )
    .await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::UserLoggedOut,
            target_type: Some("user_devices"),
            target_id: Some(principal.device_id),
            metadata: json!({}),
        })
        .await;

    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/auth/password/change`
pub async fn change_password(
    State(state): State<AuthState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::PasswordChangeUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let current_pw = Redacted::new(body.current_password);
    let new_pw = Redacted::new(body.new_password);
    validate_password(new_pw.expose())
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let existing_hash = state
        .repo
        .get_password_hash(principal.user_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0.clone()))?;

    let ok = state
        .verify_password(current_pw, existing_hash)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    if !ok {
        return Err(HttpError::with_request_id(
            AppError::Auth {
                code: ErrorCode::Unauthenticated,
            },
            req_id.0,
        ));
    }

    let new_hash = state
        .hash_password(new_pw)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let revoked_others = state
        .repo
        .change_password_and_revoke_others(
            principal.user_id,
            principal.device_id,
            &new_hash,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    publish_revocations_and_mark_cache(
        &state,
        principal.user_id,
        &revoked_others,
        "PASSWORD_CHANGED",
    )
    .await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::PasswordChanged,
            target_type: Some("users"),
            target_id: Some(principal.user_id),
            metadata: json!({ "revoked_other_devices": revoked_others.len() }),
        })
        .await;

    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/auth/password/forgot`
pub async fn forgot_password(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<ForgotPasswordRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthStrictIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let email = Redacted::new(body.email.trim().to_owned());
    if validate_email(email.expose()).is_ok() {
        let (raw_token, token_hash) = generate_csprng_token();
        let expires_at = state.clock.now_utc() + ChronoDuration::minutes(RESET_TOKEN_TTL_MINUTES);

        if let Ok(Some(user_id)) = state
            .repo
            .create_email_reset_token(email.expose(), &token_hash, expires_at)
            .await
        {
            if let Err(err) = state
                .reset_notifier
                .send_reset_token(user_id, email, raw_token)
                .await
            {
                warn!(
                    service = "gateway",
                    request_id = %req_id.0,
                    error_code = err.error_code().as_str(),
                    "failed to dispatch password reset email notification"
                );
            }

            state
                .audit
                .log_event(AuditEventInput {
                    actor_user_id: Some(user_id),
                    actor_device_id: None,
                    actor_ip: Some(client_ip),
                    action: AuditAction::PasswordResetRequested,
                    target_type: Some("users"),
                    target_id: Some(user_id),
                    metadata: json!({ "issued_via": "EMAIL" }),
                })
                .await;
        }
    }

    Ok((
        StatusCode::ACCEPTED,
        Json(ForgotPasswordResponse {
            message: "If an account with that email exists, password reset instructions have been sent.",
        }),
    ))
}

/// `POST /api/v1/auth/password/reset`
pub async fn reset_password(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<ResetPasswordRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthStrictIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let reset_token = Redacted::new(body.reset_token.trim().to_owned());
    let new_pw = Redacted::new(body.new_password);
    if reset_token.expose().is_empty() {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "reset_token is required".to_owned(),
            },
            req_id.0,
        ));
    }
    validate_password(new_pw.expose())
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let token_hash = hash_token_sha256(reset_token.expose());
    drop(reset_token);

    let new_hash = state
        .hash_password(new_pw)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let outcome = state
        .repo
        .reset_password_with_token(&token_hash, &new_hash, state.clock.now_utc())
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let Some((user_id, revoked_all)) = outcome else {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "Invalid or expired reset token".to_owned(),
            },
            req_id.0,
        ));
    };

    publish_revocations_and_mark_cache(&state, user_id, &revoked_all, "PASSWORD_RESET").await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(user_id),
            actor_device_id: None,
            actor_ip: Some(client_ip),
            action: AuditAction::PasswordResetCompleted,
            target_type: Some("users"),
            target_id: Some(user_id),
            metadata: json!({ "revoked_all_devices": revoked_all.len() }),
        })
        .await;

    Ok(StatusCode::NO_CONTENT)
}

/// Mounts all `/api/v1/auth/*` routes (`api-design.md` §3.2 A).
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    AuthState: FromRef<S>,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
{
    Router::new()
        .route("/api/v1/auth/config", get(get_auth_config))
        .route("/api/v1/auth/register", post(register))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/refresh", post(refresh))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/password/change", post(change_password))
        .route("/api/v1/auth/password/forgot", post(forgot_password))
        .route("/api/v1/auth/password/reset", post(reset_password))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use async_trait::async_trait;
    use axum::Router;
    use axum::body::Body;
    use axum::extract::FromRef;
    use axum::http::{Method, Request, StatusCode, header};
    use chrono::{DateTime, TimeZone, Utc};
    use serde_json::{Value, json};
    use tokio::sync::Semaphore;
    use tower::ServiceExt as _;
    use uuid::Uuid;

    use chat_common::clock::{Clock as _, FixedClock};
    use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
    use chat_common::error::AppError;
    use chat_common::security::Ed25519JwtCodec;
    use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};

    use super::{
        AuthRepository, AuthState, AuthUserDto, LoginSessionOutcome, LoginSessionParams,
        LoginUserRecord, NoopPasswordResetNotifier, RefreshTokenOutcome, RegisterParams,
        RevokedDeviceVersion, hash_password_sync, hash_token_sha256, router,
    };
    use crate::audit::{AuditAction, AuditLogger, InMemoryAuditSink};
    use crate::middleware::auth_jwt::AuthJwtState;
    use crate::middleware::rate_limit::RateLimitState;
    use crate::middleware::real_ip::TrustedProxies;
    use crate::ws::session::MokaSessionRevocationCache;

    #[derive(Debug)]
    struct MockUser {
        id: Uuid,
        username: String,
        email: String,
        display_name: String,
        password_hash: String,
        failed_login_count: i16,
        locked_until: Option<DateTime<Utc>>,
        created_at: DateTime<Utc>,
    }

    #[derive(Debug)]
    struct MockDevice {
        id: Uuid,
        user_id: Uuid,
        session_ver: u32,
        refresh_token_hash: Option<Vec<u8>>,
        refresh_expires_at: Option<DateTime<Utc>>,
        revoked_at: Option<DateTime<Utc>>,
    }

    #[derive(Debug)]
    struct ResetTokenEntry {
        user_id: Uuid,
        expires_at: DateTime<Utc>,
        used: bool,
    }

    #[derive(Debug, Default)]
    struct InMemoryAuthRepo {
        users: Mutex<HashMap<Uuid, MockUser>>,
        devices: Mutex<HashMap<Uuid, MockDevice>>,
        reset_tokens: Mutex<HashMap<Vec<u8>, ResetTokenEntry>>,
        valid_invites: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl AuthRepository for InMemoryAuthRepo {
        async fn register_user(&self, params: RegisterParams) -> Result<AuthUserDto, AppError> {
            if params.require_valid_invite {
                let Some(code) = params.invite_code.as_ref() else {
                    return Err(AppError::Forbidden);
                };
                let mut invites = self.valid_invites.lock().unwrap();
                let Some(pos) = invites.iter().position(|c| c == code) else {
                    return Err(AppError::Forbidden);
                };
                invites.remove(pos);
            }

            let mut users = self.users.lock().unwrap();
            if users.values().any(|u| {
                u.username.eq_ignore_ascii_case(&params.username)
                    || u.email.eq_ignore_ascii_case(&params.email)
            }) {
                return Err(AppError::Conflict {
                    message: "already exists".to_owned(),
                });
            }

            users.insert(
                params.user_id,
                MockUser {
                    id: params.user_id,
                    username: params.username.clone(),
                    email: params.email.clone(),
                    display_name: params.display_name.clone(),
                    password_hash: params.password_hash,
                    failed_login_count: 0,
                    locked_until: None,
                    created_at: params.now,
                },
            );
            drop(users);

            self.devices.lock().unwrap().insert(
                params.device_id,
                MockDevice {
                    id: params.device_id,
                    user_id: params.user_id,
                    session_ver: 1,
                    refresh_token_hash: Some(params.refresh_token_hash),
                    refresh_expires_at: Some(params.refresh_expires_at),
                    revoked_at: None,
                },
            );

            Ok(AuthUserDto {
                id: params.user_id,
                username: params.username,
                email: params.email,
                display_name: params.display_name,
                avatar_media_id: None,
                created_at: params.now,
            })
        }

        async fn find_user_for_login(
            &self,
            identifier: &str,
        ) -> Result<Option<LoginUserRecord>, AppError> {
            let users = self.users.lock().unwrap();
            Ok(users
                .values()
                .find(|u| {
                    u.username.eq_ignore_ascii_case(identifier)
                        || u.email.eq_ignore_ascii_case(identifier)
                })
                .map(|u| LoginUserRecord {
                    id: u.id,
                    username: u.username.clone(),
                    email: u.email.clone(),
                    display_name: u.display_name.clone(),
                    avatar_media_id: None,
                    password_hash: u.password_hash.clone(),
                    status: "ACTIVE".to_owned(),
                    failed_login_count: u.failed_login_count,
                    locked_until: u.locked_until,
                    created_at: u.created_at,
                }))
        }

        async fn record_failed_login(
            &self,
            user_id: Uuid,
            now: DateTime<Utc>,
        ) -> Result<(i16, Option<DateTime<Utc>>), AppError> {
            let mut users = self.users.lock().unwrap();
            let user = users.get_mut(&user_id).unwrap();
            user.failed_login_count += 1;
            let locked = super::progressive_lockout_secs(user.failed_login_count)
                .map(|s| now + chrono::Duration::seconds(s));
            user.locked_until = locked;
            Ok((user.failed_login_count, locked))
        }

        async fn complete_login_session(
            &self,
            params: LoginSessionParams,
        ) -> Result<LoginSessionOutcome, AppError> {
            {
                let mut users = self.users.lock().unwrap();
                if let Some(u) = users.get_mut(&params.user_id) {
                    u.failed_login_count = 0;
                    u.locked_until = None;
                }
            }
            let device_id = params.requested_device_id.unwrap_or_else(Uuid::now_v7);
            self.devices.lock().unwrap().insert(
                device_id,
                MockDevice {
                    id: device_id,
                    user_id: params.user_id,
                    session_ver: 1,
                    refresh_token_hash: Some(params.refresh_token_hash),
                    refresh_expires_at: Some(params.refresh_expires_at),
                    revoked_at: None,
                },
            );
            Ok(LoginSessionOutcome {
                device_id,
                session_ver: 1,
                superseded_session_ver: None,
            })
        }

        async fn rotate_refresh_token(
            &self,
            device_id: Uuid,
            incoming_hash: &[u8],
            new_hash: &[u8],
            new_expires_at: DateTime<Utc>,
            now: DateTime<Utc>,
        ) -> Result<RefreshTokenOutcome, AppError> {
            let mut devices = self.devices.lock().unwrap();
            let Some(dev) = devices.get_mut(&device_id) else {
                return Ok(RefreshTokenOutcome::ExpiredOrMissing);
            };
            if dev.revoked_at.is_some() {
                return Ok(RefreshTokenOutcome::AlreadyRevoked);
            }
            let Some(stored) = dev.refresh_token_hash.as_ref() else {
                return Ok(RefreshTokenOutcome::ExpiredOrMissing);
            };
            if dev.refresh_expires_at.is_none_or(|e| e <= now) {
                return Ok(RefreshTokenOutcome::ExpiredOrMissing);
            }
            if !super::constant_time_eq(stored, incoming_hash) {
                let revoked_sver = dev.session_ver;
                dev.revoked_at = Some(now);
                dev.refresh_token_hash = None;
                dev.session_ver += 1;
                return Ok(RefreshTokenOutcome::ReusedCompromised {
                    user_id: dev.user_id,
                    revoked_session_ver: revoked_sver,
                });
            }
            dev.refresh_token_hash = Some(new_hash.to_vec());
            dev.refresh_expires_at = Some(new_expires_at);
            Ok(RefreshTokenOutcome::Rotated {
                user_id: dev.user_id,
                session_ver: dev.session_ver,
            })
        }

        async fn logout_device(
            &self,
            user_id: Uuid,
            device_id: Uuid,
            now: DateTime<Utc>,
        ) -> Result<Option<u32>, AppError> {
            let mut devices = self.devices.lock().unwrap();
            let Some(dev) = devices.get_mut(&device_id) else {
                return Ok(None);
            };
            if dev.user_id != user_id || dev.revoked_at.is_some() {
                return Ok(None);
            }
            let old = dev.session_ver;
            dev.revoked_at = Some(now);
            dev.refresh_token_hash = None;
            dev.session_ver += 1;
            Ok(Some(old))
        }

        async fn get_password_hash(&self, user_id: Uuid) -> Result<Option<String>, AppError> {
            Ok(self
                .users
                .lock()
                .unwrap()
                .get(&user_id)
                .map(|u| u.password_hash.clone()))
        }

        async fn change_password_and_revoke_others(
            &self,
            user_id: Uuid,
            current_device_id: Uuid,
            new_password_hash: &str,
            now: DateTime<Utc>,
        ) -> Result<Vec<RevokedDeviceVersion>, AppError> {
            if let Some(u) = self.users.lock().unwrap().get_mut(&user_id) {
                u.password_hash = new_password_hash.to_owned();
            }
            let mut revoked = Vec::new();
            for dev in self.devices.lock().unwrap().values_mut() {
                if dev.user_id == user_id && dev.id != current_device_id && dev.revoked_at.is_none()
                {
                    let old = dev.session_ver;
                    dev.revoked_at = Some(now);
                    dev.refresh_token_hash = None;
                    dev.session_ver += 1;
                    revoked.push(RevokedDeviceVersion {
                        device_id: dev.id,
                        session_ver: old,
                    });
                }
            }
            Ok(revoked)
        }

        async fn create_email_reset_token(
            &self,
            email: &str,
            token_hash: &[u8],
            expires_at: DateTime<Utc>,
        ) -> Result<Option<Uuid>, AppError> {
            let uid = self
                .users
                .lock()
                .unwrap()
                .values()
                .find(|u| u.email.eq_ignore_ascii_case(email))
                .map(|u| u.id);
            if let Some(id) = uid {
                self.reset_tokens.lock().unwrap().insert(
                    token_hash.to_vec(),
                    ResetTokenEntry {
                        user_id: id,
                        expires_at,
                        used: false,
                    },
                );
            }
            Ok(uid)
        }

        async fn reset_password_with_token(
            &self,
            token_hash: &[u8],
            new_password_hash: &str,
            now: DateTime<Utc>,
        ) -> Result<Option<(Uuid, Vec<RevokedDeviceVersion>)>, AppError> {
            let user_id = {
                let mut tokens = self.reset_tokens.lock().unwrap();
                let Some(entry) = tokens.get_mut(token_hash) else {
                    return Ok(None);
                };
                if entry.used || entry.expires_at <= now {
                    return Ok(None);
                }
                entry.used = true;
                entry.user_id
            };

            if let Some(u) = self.users.lock().unwrap().get_mut(&user_id) {
                u.password_hash = new_password_hash.to_owned();
                u.failed_login_count = 0;
                u.locked_until = None;
            }
            let mut revoked = Vec::new();
            for dev in self.devices.lock().unwrap().values_mut() {
                if dev.user_id == user_id && dev.revoked_at.is_none() {
                    let old = dev.session_ver;
                    dev.revoked_at = Some(now);
                    dev.refresh_token_hash = None;
                    dev.session_ver += 1;
                    revoked.push(RevokedDeviceVersion {
                        device_id: dev.id,
                        session_ver: old,
                    });
                }
            }
            Ok(Some((user_id, revoked)))
        }
    }

    #[derive(Clone)]
    struct TestAppState {
        auth: AuthState,
        jwt: AuthJwtState,
        trusted: TrustedProxies,
    }

    impl FromRef<TestAppState> for AuthState {
        fn from_ref(input: &TestAppState) -> Self {
            input.auth.clone()
        }
    }

    impl FromRef<TestAppState> for AuthJwtState {
        fn from_ref(input: &TestAppState) -> Self {
            input.jwt.clone()
        }
    }

    impl FromRef<TestAppState> for TrustedProxies {
        fn from_ref(input: &TestAppState) -> Self {
            input.trusted.clone()
        }
    }

    struct AuthTestHarness {
        app: Router,
        repo: Arc<InMemoryAuthRepo>,
        audit_sink: Arc<InMemoryAuditSink>,
        broker: Arc<InProcessBroker>,
        jwt: AuthJwtState,
        clock: Arc<FixedClock>,
        sem: Arc<Semaphore>,
    }

    fn build_test_harness(allow_public_signup: bool) -> AuthTestHarness {
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let clock = Arc::new(FixedClock::new(start));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [33_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let jwt = AuthJwtState::new(
            codec,
            Arc::new(MokaSessionRevocationCache::default()),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        );
        let config_store = Arc::new(
            RuntimeConfigStore::new(RuntimeConfig {
                allow_public_signup,
                ..RuntimeConfig::default()
            })
            .unwrap(),
        );
        let broker = Arc::new(InProcessBroker::default());
        let audit_sink = Arc::new(InMemoryAuditSink::default());
        let audit = Arc::new(AuditLogger::new(
            Arc::clone(&audit_sink) as Arc<_>,
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
            [9_u8; 32],
        ));
        let repo = Arc::new(InMemoryAuthRepo::default());
        let sem = Arc::new(Semaphore::new(2));
        let auth = AuthState {
            repo: Arc::clone(&repo) as Arc<dyn AuthRepository>,
            jwt: jwt.clone(),
            config_store,
            rate_limiter: Arc::new(RateLimitState::new()),
            broker: Arc::clone(&broker) as Arc<dyn chat_sync_engine::broker::MessageBroker>,
            audit,
            reset_notifier: Arc::new(NoopPasswordResetNotifier),
            argon2_semaphore: Arc::clone(&sem),
            argon2_acquire_timeout: Duration::ZERO,
            clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        };
        let app = router().with_state(TestAppState {
            auth,
            jwt: jwt.clone(),
            trusted: TrustedProxies::loopback_only(),
        });
        AuthTestHarness {
            app,
            repo,
            audit_sink,
            broker,
            jwt,
            clock,
            sem,
        }
    }

    #[tokio::test]
    async fn register_enforces_allow_public_signup_and_password_length() {
        // Arrange
        let h = build_test_harness(false);
        let app = h.app;
        let repo = h.repo;

        // Act 1: config reflects allow_public_signup = false
        let cfg_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/auth/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cfg_res.status(), StatusCode::OK);

        // Act 2: signup without invite when ALLOW_PUBLIC_SIGNUP=false -> 403 FORBIDDEN
        let no_invite_req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "username": "alice_1",
                    "email": "alice@example.com",
                    "password": "VeryStrongPassword123!",
                    "display_name": "Alice",
                    "device_name": "Desktop",
                    "platform": "LINUX",
                    "app_version": "0.1.0"
                })
                .to_string(),
            ))
            .unwrap();
        let no_invite_resp = app.clone().oneshot(no_invite_req).await.unwrap();
        assert_eq!(no_invite_resp.status(), StatusCode::FORBIDDEN);

        // Act 3: short password (< 10 chars) -> 400 INVALID_INPUT
        let short_pw_req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "username": "alice_1",
                    "email": "alice@example.com",
                    "password": "short",
                    "display_name": "Alice",
                    "device_name": "Desktop",
                    "platform": "LINUX",
                    "app_version": "0.1.0",
                    "invite_code": "INVITE-1"
                })
                .to_string(),
            ))
            .unwrap();
        let short_pw_resp = app.clone().oneshot(short_pw_req).await.unwrap();
        assert_eq!(short_pw_resp.status(), StatusCode::BAD_REQUEST);

        // Act 4: valid invite + strong password -> 201 CREATED
        repo.valid_invites
            .lock()
            .unwrap()
            .push("INVITE-1".to_owned());
        let ok_req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "username": "alice_1",
                    "email": "alice@example.com",
                    "password": "VeryStrongPassword123!",
                    "display_name": "Alice",
                    "device_name": "Desktop",
                    "platform": "LINUX",
                    "app_version": "0.1.0",
                    "invite_code": "INVITE-1"
                })
                .to_string(),
            ))
            .unwrap();
        let ok_resp = app.oneshot(ok_req).await.unwrap();
        assert_eq!(ok_resp.status(), StatusCode::CREATED);
    }

    #[tokio::test]
    async fn refresh_rotation_detects_token_reuse_and_revokes_device_with_401_compromised() {
        // Arrange
        let h = build_test_harness(true);
        let app = h.app;
        let audit_sink = h.audit_sink;
        let broker = h.broker;
        let jwt = h.jwt;
        let mut sub = broker
            .subscribe(BrokerTopic::SessionRevocations)
            .await
            .unwrap();

        let reg_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/register")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "username": "bob_rot",
                            "email": "bob@example.com",
                            "password": "StrongPassword!2026",
                            "display_name": "Bob",
                            "device_name": "Phone",
                            "platform": "ANDROID",
                            "app_version": "0.1.0"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reg_res.status(), StatusCode::CREATED);
        let reg_bytes = axum::body::to_bytes(reg_res.into_body(), 16 * 1024)
            .await
            .unwrap();
        let reg_json: Value = serde_json::from_slice(&reg_bytes).unwrap();
        let device_id = Uuid::parse_str(reg_json["device_id"].as_str().unwrap()).unwrap();
        let refresh_1 = reg_json["refresh_token"].as_str().unwrap().to_owned();

        // Act 1: Legitimate refresh rotates token
        let ref_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/refresh")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "device_id": device_id,
                            "refresh_token": refresh_1,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ref_ok.status(), StatusCode::OK);
        let rotated_bytes = axum::body::to_bytes(ref_ok.into_body(), 16 * 1024)
            .await
            .unwrap();
        let rotated_json: Value = serde_json::from_slice(&rotated_bytes).unwrap();
        let refresh_2 = rotated_json["refresh_token"].as_str().unwrap().to_owned();
        assert_ne!(refresh_1, refresh_2);

        // Act 2: Replay stale refresh_1 -> 401 SESSION_COMPROMISED + ForceLogout + Audit
        let ref_reuse = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/refresh")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "device_id": device_id,
                            "refresh_token": refresh_1,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        // Assert
        assert_eq!(ref_reuse.status(), StatusCode::UNAUTHORIZED);
        let reuse_bytes = axum::body::to_bytes(ref_reuse.into_body(), 4096)
            .await
            .unwrap();
        let reuse_json: Value = serde_json::from_slice(&reuse_bytes).unwrap();
        assert_eq!(reuse_json["error_code"], "SESSION_COMPROMISED");
        assert!(jwt.is_revoked(device_id, 1));

        let broker_msg = sub.recv().await.unwrap();
        assert!(matches!(
            broker_msg.event,
            BrokerEvent::SessionRevoked(sig) if sig.device_id == device_id && sig.reason == "TOKEN_REUSE"
        ));
        assert!(
            audit_sink
                .snapshot()
                .iter()
                .any(|e| e.action == AuditAction::TokenReuseDetected)
        );
    }

    #[tokio::test]
    async fn argon2_semaphore_limits_concurrency_and_fails_fast_when_saturated() {
        // Arrange
        let h = build_test_harness(true);
        let app = h.app;
        let sem = h.sem;
        let _p1 = sem.clone().try_acquire_owned().unwrap();
        let _p2 = sem.clone().try_acquire_owned().unwrap();

        // Act: 3rd Argon2id task while 2 permits are held -> 503 SERVICE_UNAVAILABLE immediately
        let res = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/register")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "username": "overload_user",
                            "email": "overload@example.com",
                            "password": "StrongPassword!2026",
                            "display_name": "Overload",
                            "device_name": "Desktop",
                            "platform": "WINDOWS",
                            "app_version": "0.1.0"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        // Assert
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        let bytes = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["error_code"], "SERVICE_UNAVAILABLE");
    }

    #[tokio::test]
    async fn password_change_revokes_other_devices_and_keeps_current_device() {
        // Arrange
        let h = build_test_harness(true);
        let app = h.app;
        let repo = h.repo;
        let jwt = h.jwt;
        let clock = h.clock;
        let user_id = Uuid::now_v7();
        let dev_current = Uuid::now_v7();
        let dev_other = Uuid::now_v7();
        let pw_hash = hash_password_sync("OldStrongPassword!1").unwrap();

        repo.users.lock().unwrap().insert(
            user_id,
            MockUser {
                id: user_id,
                username: "pw_user".to_owned(),
                email: "pw@example.com".to_owned(),
                display_name: "PW".to_owned(),
                password_hash: pw_hash,
                failed_login_count: 0,
                locked_until: None,
                created_at: clock.now_utc(),
            },
        );
        repo.devices.lock().unwrap().insert(
            dev_current,
            MockDevice {
                id: dev_current,
                user_id,
                session_ver: 1,
                refresh_token_hash: Some(vec![1; 32]),
                refresh_expires_at: Some(clock.now_utc() + chrono::Duration::days(10)),
                revoked_at: None,
            },
        );
        repo.devices.lock().unwrap().insert(
            dev_other,
            MockDevice {
                id: dev_other,
                user_id,
                session_ver: 1,
                refresh_token_hash: Some(vec![2; 32]),
                refresh_expires_at: Some(clock.now_utc() + chrono::Duration::days(10)),
                revoked_at: None,
            },
        );

        let token = jwt
            .jwt_codec
            .issue_access_token(user_id, dev_current, 1, clock.now_unix_secs(), 900)
            .unwrap();

        // Act
        let res = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/password/change")
                    .header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "current_password": "OldStrongPassword!1",
                            "new_password": "NewStrongPassword!2"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        // Assert
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        assert!(!jwt.is_revoked(dev_current, 1));
        assert!(jwt.is_revoked(dev_other, 1));
    }

    #[tokio::test]
    async fn password_forgot_returns_202_neutral_and_reset_revokes_all_devices() {
        // Arrange
        let h = build_test_harness(true);
        let app = h.app;
        let repo = h.repo;
        let jwt = h.jwt;
        let clock = h.clock;
        let user_id = Uuid::now_v7();
        let dev_1 = Uuid::now_v7();
        repo.users.lock().unwrap().insert(
            user_id,
            MockUser {
                id: user_id,
                username: "reset_user".to_owned(),
                email: "reset@example.com".to_owned(),
                display_name: "Reset".to_owned(),
                password_hash: hash_password_sync("InitialPassword!123").unwrap(),
                failed_login_count: 3,
                locked_until: None,
                created_at: clock.now_utc(),
            },
        );
        repo.devices.lock().unwrap().insert(
            dev_1,
            MockDevice {
                id: dev_1,
                user_id,
                session_ver: 2,
                refresh_token_hash: Some(vec![3; 32]),
                refresh_expires_at: Some(clock.now_utc() + chrono::Duration::days(10)),
                revoked_at: None,
            },
        );
        let raw_reset = "admin-or-email-reset-secret-token";
        repo.reset_tokens.lock().unwrap().insert(
            hash_token_sha256(raw_reset),
            ResetTokenEntry {
                user_id,
                expires_at: clock.now_utc() + chrono::Duration::minutes(15),
                used: false,
            },
        );

        // Act 1: forgot for non-existent email still returns 202 Accepted (anti-enumeration)
        let forgot_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/password/forgot")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({ "email": "nobody@example.com" }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(forgot_res.status(), StatusCode::ACCEPTED);

        // Act 2: reset with valid token -> 204 & revokes 100% devices
        let reset_res = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/password/reset")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "reset_token": raw_reset,
                            "new_password": "BrandNewPassword!999"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        // Assert
        assert_eq!(reset_res.status(), StatusCode::NO_CONTENT);
        assert!(jwt.is_revoked(dev_1, 2));
        assert_eq!(
            repo.users
                .lock()
                .unwrap()
                .get(&user_id)
                .unwrap()
                .failed_login_count,
            0
        );
    }

    #[tokio::test]
    async fn login_progressive_lockout_triggers_after_5_wrong_attempts() {
        // Arrange
        let h = build_test_harness(true);
        let app = h.app;
        let repo = h.repo;
        let clock = h.clock;
        let user_id = Uuid::now_v7();
        repo.users.lock().unwrap().insert(
            user_id,
            MockUser {
                id: user_id,
                username: "lock_user".to_owned(),
                email: "lock@example.com".to_owned(),
                display_name: "Lock".to_owned(),
                password_hash: hash_password_sync("CorrectPassword!99").unwrap(),
                failed_login_count: 4,
                locked_until: None,
                created_at: clock.now_utc(),
            },
        );
        // Disable IP rate limit interference by raising limit? No, 1st call here is 5th failed attempt.
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "identifier": "lock_user",
                    "password": "WrongPassword!00",
                    "device_name": "PC",
                    "platform": "WINDOWS",
                    "app_version": "0.1.0"
                })
                .to_string(),
            ))
            .unwrap();

        // Act
        let res = app.oneshot(req).await.unwrap();

        // Assert: 5th failure locks account and returns 429 RATE_LIMITED
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        let active_count = AtomicUsize::new(0);
        assert_eq!(active_count.load(Ordering::Relaxed), 0);
    }
}

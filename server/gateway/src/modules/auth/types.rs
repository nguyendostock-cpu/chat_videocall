//! DTOs, constants and Parse-Don't-Validate inputs for `/api/v1/auth/*` (`WP-02`).

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::Redacted;

use super::domain::{
    validate_device_meta, validate_display_name, validate_email, validate_password,
    validate_username,
};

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

/// Validated signup payload parsed at the HTTP boundary (`Parse, Don't Validate`).
#[derive(Debug)]
pub(crate) struct ValidatedRegisterInput {
    pub(crate) username: String,
    pub(crate) email: String,
    pub(crate) password: Redacted<String>,
    pub(crate) display_name: String,
    pub(crate) device_name: String,
    pub(crate) platform: String,
    pub(crate) app_version: String,
    pub(crate) invite_code: Option<String>,
}

impl ValidatedRegisterInput {
    pub(crate) fn parse(body: RegisterRequest, allow_public: bool) -> Result<Self, AppError> {
        let password = Redacted::new(body.password);
        validate_password(password.expose())?;
        let username = validate_username(&body.username)?;
        let email = validate_email(&body.email)?;
        let display_name = validate_display_name(&body.display_name)?;
        let (device_name, platform, app_version) =
            validate_device_meta(&body.device_name, &body.platform, &body.app_version)?;
        let invite_code = body
            .invite_code
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        if !allow_public && invite_code.is_none() {
            return Err(AppError::Forbidden);
        }

        Ok(Self {
            username,
            email,
            password,
            display_name,
            device_name,
            platform,
            app_version,
            invite_code,
        })
    }
}

/// Validated login payload parsed at the HTTP boundary.
#[derive(Debug)]
pub(crate) struct ValidatedLoginInput {
    pub(crate) identifier: String,
    pub(crate) password: Redacted<String>,
    pub(crate) device_id: Option<Uuid>,
    pub(crate) device_name: String,
    pub(crate) platform: String,
    pub(crate) app_version: String,
}

impl ValidatedLoginInput {
    pub(crate) fn parse(body: LoginRequest) -> Result<Self, AppError> {
        let password = Redacted::new(body.password);
        let identifier = body.identifier.trim();
        if identifier.is_empty() || password.expose().is_empty() {
            return Err(AppError::InvalidInput {
                message: "identifier and password are required".to_owned(),
            });
        }
        let (device_name, platform, app_version) =
            validate_device_meta(&body.device_name, &body.platform, &body.app_version)?;
        Ok(Self {
            identifier: identifier.to_owned(),
            password,
            device_id: body.device_id,
            device_name,
            platform,
            app_version,
        })
    }
}

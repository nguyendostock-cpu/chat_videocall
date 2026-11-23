//! Repository records, session outcomes, and Parse-Don't-Validate inputs for `/api/v1/auth/*`.

use std::fmt;

use chrono::{DateTime, Utc};
use sqlx::FromRow;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::Redacted;

use super::super::domain::{
    validate_device_meta, validate_display_name, validate_email, validate_password,
    validate_username,
};
use super::{LoginRequest, RegisterRequest};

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

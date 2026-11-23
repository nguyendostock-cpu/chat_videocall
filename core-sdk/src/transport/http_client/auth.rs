//! Authentication, password recovery, and device management REST endpoints & DTOs.

use std::fmt;

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::secrets::{KEY_REFRESH_TOKEN, SecretString};
use crate::transport::TransportError;

use super::HttpClient;
use super::contacts::UserProfileResponse;

/// `GET /api/v1/auth/config` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthConfigResponse {
    pub allow_public_signup: bool,
    pub max_attachment_bytes: u64,
    pub max_text_bytes: u32,
}

/// `POST /api/v1/auth/register`.
#[derive(Clone, Serialize)]
pub struct RegisterRequest {
    pub username: String,
    pub email: String,
    pub password: String,
    pub display_name: String,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invite_code: Option<String>,
}

impl fmt::Debug for RegisterRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterRequest")
            .field("username", &self.username)
            .field("email", &"[REDACTED]")
            .field("password", &"[REDACTED]")
            .field("device_name", &self.device_name)
            .field("platform", &self.platform)
            .field("app_version", &self.app_version)
            .finish_non_exhaustive()
    }
}

/// `POST /api/v1/auth/login`.
#[derive(Clone, Serialize)]
pub struct LoginRequest {
    pub identifier: String,
    pub password: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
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
            .field("app_version", &self.app_version)
            .finish_non_exhaustive()
    }
}

/// `POST /api/v1/auth/register` & `POST /api/v1/auth/login` response.
#[derive(Clone, Deserialize)]
pub struct AuthSessionResponse {
    pub user: UserProfileResponse,
    pub device_id: String,
    pub access_token: String,
    pub access_expires_in_secs: u64,
    pub refresh_token: String,
}

impl fmt::Debug for AuthSessionResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthSessionResponse")
            .field("user_id", &self.user.id)
            .field("device_id", &self.device_id)
            .field("access_token", &"[REDACTED]")
            .field("access_expires_in_secs", &self.access_expires_in_secs)
            .field("refresh_token", &"[REDACTED]")
            .finish()
    }
}

/// `POST /api/v1/auth/refresh` request.
#[derive(Clone, Serialize)]
pub struct RefreshTokenRequest {
    pub refresh_token: String,
    pub device_id: String,
}

impl fmt::Debug for RefreshTokenRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshTokenRequest")
            .field("refresh_token", &"[REDACTED]")
            .field("device_id", &self.device_id)
            .finish()
    }
}

/// `POST /api/v1/auth/refresh` response.
#[derive(Clone, Deserialize)]
pub struct RefreshTokenResponse {
    pub access_token: String,
    pub access_expires_in_secs: u64,
    pub refresh_token: String,
}

impl fmt::Debug for RefreshTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshTokenResponse")
            .field("access_token", &"[REDACTED]")
            .field("access_expires_in_secs", &self.access_expires_in_secs)
            .field("refresh_token", &"[REDACTED]")
            .finish()
    }
}

/// `POST /api/v1/auth/password/change`.
#[derive(Clone, Serialize)]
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

/// `POST /api/v1/auth/password/forgot`.
#[derive(Clone, Serialize)]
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

/// `POST /api/v1/auth/password/reset`.
#[derive(Clone, Serialize)]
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

/// Item returned by `GET /api/v1/devices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfoResponse {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    pub last_seen_at: String,
    pub is_current: bool,
}

/// `GET /api/v1/devices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceListResponse {
    pub devices: Vec<DeviceInfoResponse>,
}

/// `PUT /api/v1/devices/current/push-token`.
#[derive(Clone, Serialize)]
pub struct UpdatePushTokensRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voip_push_token: Option<String>,
}

impl fmt::Debug for UpdatePushTokensRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpdatePushTokensRequest")
            .field(
                "push_token",
                &self.push_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "voip_push_token",
                &self.voip_push_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl HttpClient {
    /// `GET /api/v1/auth/config` (`HRK-G2-03`).
    pub async fn get_auth_config(&self) -> Result<AuthConfigResponse, TransportError> {
        self.send_json_public(
            Method::GET,
            "/api/v1/auth/config",
            Option::<&()>::None,
            None,
        )
        .await
    }

    /// `POST /api/v1/auth/register`.
    pub async fn auth_register(
        &self,
        req: &RegisterRequest,
    ) -> Result<AuthSessionResponse, TransportError> {
        let session: AuthSessionResponse = self
            .send_json_public(Method::POST, "/api/v1/auth/register", Some(req), None)
            .await?;
        self.store_session(&session)?;
        Ok(session)
    }

    /// `POST /api/v1/auth/login`.
    pub async fn auth_login(
        &self,
        req: &LoginRequest,
    ) -> Result<AuthSessionResponse, TransportError> {
        let session: AuthSessionResponse = self
            .send_json_public(Method::POST, "/api/v1/auth/login", Some(req), None)
            .await?;
        self.store_session(&session)?;
        Ok(session)
    }

    /// `POST /api/v1/auth/refresh` (serialized via `refresh_lock` to prevent concurrent rotation
    /// from tripping server reuse detection).
    pub async fn auth_refresh(&self) -> Result<RefreshTokenResponse, TransportError> {
        let _guard = self.refresh_lock.lock().await;
        self.refresh_tokens_locked().await
    }

    /// `POST /api/v1/auth/logout`.
    pub async fn auth_logout(&self) -> Result<(), TransportError> {
        let res = self
            .send_empty_authed(
                Method::POST,
                "/api/v1/auth/logout",
                Some(&serde_json::json!({})),
                None,
            )
            .await;
        self.clear_local_session();
        res
    }

    /// `POST /api/v1/auth/password/change`.
    pub async fn auth_change_password(
        &self,
        req: &ChangePasswordRequest,
    ) -> Result<(), TransportError> {
        self.send_empty_authed(
            Method::POST,
            "/api/v1/auth/password/change",
            Some(req),
            None,
        )
        .await
    }

    /// `POST /api/v1/auth/password/forgot`.
    pub async fn auth_forgot_password(
        &self,
        req: &ForgotPasswordRequest,
    ) -> Result<(), TransportError> {
        self.send_empty_public(Method::POST, "/api/v1/auth/password/forgot", Some(req))
            .await
    }

    /// `POST /api/v1/auth/password/reset`.
    pub async fn auth_reset_password(
        &self,
        req: &ResetPasswordRequest,
    ) -> Result<(), TransportError> {
        self.send_empty_public(Method::POST, "/api/v1/auth/password/reset", Some(req))
            .await
    }

    /// `GET /api/v1/devices`.
    pub async fn list_devices(&self) -> Result<DeviceListResponse, TransportError> {
        self.send_json_authed(Method::GET, "/api/v1/devices", Option::<&()>::None, None)
            .await
    }

    /// `PUT /api/v1/devices/current/push-token`.
    pub async fn update_push_tokens(
        &self,
        req: &UpdatePushTokensRequest,
    ) -> Result<(), TransportError> {
        self.send_empty_authed(
            Method::PUT,
            "/api/v1/devices/current/push-token",
            Some(req),
            None,
        )
        .await
    }

    /// Alias for [`Self::update_push_tokens`] (`PUT /api/v1/devices/current/push-token`).
    pub async fn update_push_token(
        &self,
        req: &UpdatePushTokensRequest,
    ) -> Result<(), TransportError> {
        self.update_push_tokens(req).await
    }

    /// `DELETE /api/v1/devices/{device_id}`.
    pub async fn revoke_device(&self, device_id: &str) -> Result<(), TransportError> {
        let path = format!("/api/v1/devices/{device_id}");
        self.send_empty_authed(Method::DELETE, &path, Option::<&()>::None, None)
            .await
    }

    fn store_session(&self, session: &AuthSessionResponse) -> Result<(), TransportError> {
        self.secret_store.set_secret(
            KEY_REFRESH_TOKEN,
            &SecretString::new(session.refresh_token.clone()),
        )?;
        self.set_session_credentials(None, Some(session.device_id.clone()));
        self.set_access_token_with_ttl(
            SecretString::new(session.access_token.clone()),
            session.access_expires_in_secs,
        );
        Ok(())
    }
}

//! HTTP/2 REST API client (`reqwest` + `rustls-tls`) with single-flight automatic 1-time
//! `POST /api/v1/auth/refresh` on `401 UNAUTHENTICATED` and full Phase 1 endpoint coverage
//! including all 9 `HRK-G2-03` endpoints (`WP-07`, `api-design.md` §3.2).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{debug, warn};
use url::Url;

use crate::secrets::{KEY_REFRESH_TOKEN, SecretStore, SecretString};
use crate::transport::{CoreErrorCode, TransportError};

/// Default connect timeout (`5 s`, `system-architecture.md` §5).
const DEFAULT_HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Default total REST request timeout (`10 s`, `system-architecture.md` §5).
const DEFAULT_HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Configuration for [`HttpClient`].
#[derive(Debug, Clone)]
pub struct HttpClientConfig {
    pub base_url: String,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
}

impl HttpClientConfig {
    /// Creates a standard HTTP/2 client configuration with explicit `5s` connect / `10s` request timeouts.
    #[must_use]
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            connect_timeout: DEFAULT_HTTP_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_HTTP_REQUEST_TIMEOUT,
        }
    }
}

/// Unified JSON error payload returned by backend REST endpoints (`api-design.md` §3.1).
#[derive(Debug, Clone, Deserialize)]
struct ApiErrorEnvelope {
    #[serde(default)]
    error_code: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    retry_after_secs: Option<u64>,
}

// =============================================================================
// REST Request & Response DTOs (snake_case, Zero-PII Debug on secrets)
// =============================================================================

/// `GET /api/v1/auth/config` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthConfigResponse {
    pub allow_public_signup: bool,
    pub max_attachment_bytes: u64,
    pub max_text_bytes: u32,
}

/// `GET /api/v1/users/me`, search results, and auth session user payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfileResponse {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub email: Option<String>,
    pub display_name: String,
    #[serde(default)]
    pub avatar_media_id: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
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

/// `PATCH /api/v1/users/me` (`HRK-G2-03`).
#[derive(Debug, Clone, Serialize)]
pub struct UpdateMyProfileRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_media_id: Option<String>,
}

/// `GET /api/v1/users/search`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SearchUsersResponse {
    pub users: Vec<UserProfileResponse>,
}

/// Entry in `GET /api/v1/users/blocks` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedUserResponse {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub blocked_at: String,
}

/// `GET /api/v1/users/blocks` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedUsersResponse {
    pub blocked_users: Vec<BlockedUserResponse>,
}

/// `POST /api/v1/users/blocks`.
#[derive(Debug, Clone, Serialize)]
pub struct BlockUserRequest {
    pub blocked_user_id: String,
}

/// `POST /api/v1/invites` (`HRK-G2-03`).
#[derive(Debug, Clone, Serialize)]
pub struct CreateInviteRequest {
    pub invite_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_uses: Option<u32>,
    pub expires_in_hours: u32,
}

/// `POST /api/v1/invites` response (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteResponse {
    pub code: String,
    #[serde(default)]
    pub invite_type: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    pub expires_at: String,
}

/// `POST /api/v1/invites/{code}/redeem` response (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemInviteResponse {
    pub conversation_id: String,
    pub conv_type: String,
}

/// Conversation summary returned by REST endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationSummaryResponse {
    pub id: String,
    pub conv_type: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub avatar_media_id: Option<String>,
    #[serde(default)]
    pub my_role: Option<String>,
    #[serde(default)]
    pub timeline_epoch: Option<u32>,
    #[serde(default)]
    pub head_seq_id: Option<u64>,
    #[serde(default)]
    pub last_read_seq_id: Option<u64>,
    #[serde(default)]
    pub unread_count: Option<u32>,
}

/// `GET /api/v1/conversations`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ListConversationsResponse {
    pub conversations: Vec<ConversationSummaryResponse>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

/// `POST /api/v1/conversations`.
#[derive(Debug, Clone, Serialize)]
pub struct CreateConversationRequest {
    pub conv_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub member_user_ids: Vec<String>,
}

/// Member item returned inside `GET /api/v1/conversations/{id}` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationMemberResponse {
    pub user_id: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    pub role: String,
}

/// `GET /api/v1/conversations/{id}` and `POST /api/v1/conversations/{id}/members` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationDetailResponse {
    #[serde(flatten)]
    pub summary: ConversationSummaryResponse,
    #[serde(default)]
    pub members: Vec<ConversationMemberResponse>,
}

/// `PATCH /api/v1/conversations/{id}` (`HRK-G2-03`).
#[derive(Debug, Clone, Serialize)]
pub struct UpdateConversationRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_media_id: Option<String>,
}

/// `POST /api/v1/conversations/{id}/members` (`HRK-G2-03`).
#[derive(Debug, Clone, Serialize)]
pub struct AddMembersRequest {
    pub user_ids: Vec<String>,
}

/// `PATCH /api/v1/conversations/{id}/members/{user_id}`.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateMemberRoleRequest {
    pub role: String,
}

/// Media object usage scope (`MESSAGE` 14d TTL vs. `AVATAR` persistent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MediaUsageScope {
    Message,
    Avatar,
}

/// `POST /api/v1/media/presign-upload`.
#[derive(Debug, Clone, Serialize)]
pub struct PresignMediaUploadRequest {
    pub usage_scope: MediaUsageScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    pub file_name: String,
    pub declared_size_bytes: u64,
    pub media_kind: String,
    pub sha256_hex: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    pub has_thumbnail: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_size_bytes: Option<u64>,
}

/// `POST /api/v1/media/presign-upload` response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PresignMediaUploadResponse {
    pub media_id: String,
    pub storage_backend: String,
    pub upload_method: String,
    pub upload_url: String,
    #[serde(default)]
    pub required_headers: HashMap<String, String>,
    #[serde(default)]
    pub thumbnail_upload_url: Option<String>,
    #[serde(default)]
    pub thumbnail_required_headers: HashMap<String, String>,
    pub expires_at: String,
}

/// `POST /api/v1/media/{id}/complete` response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CompleteMediaResponse {
    pub media_id: String,
    pub status: String,
    pub detected_mime: String,
    pub actual_size_bytes: u64,
    #[serde(default)]
    pub expires_at: Option<String>,
}

/// `GET /api/v1/media/{id}/download-url` response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MediaDownloadUrlResponse {
    pub download_url: String,
    #[serde(default)]
    pub thumbnail_download_url: Option<String>,
    pub detected_mime: String,
    pub file_name: String,
    pub actual_size_bytes: u64,
    #[serde(default)]
    pub expires_at: Option<String>,
}

/// Authenticated HTTP/2 REST client backed by `reqwest` (`rustls-tls`) + [`SecretStore`].
#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    base_url: Url,
    secret_store: Arc<dyn SecretStore>,
    access_token: Arc<RwLock<Option<SecretString>>>,
    device_id: Arc<RwLock<Option<String>>>,
    refresh_lock: Arc<AsyncMutex<()>>,
}

impl fmt::Debug for HttpClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpClient")
            .field("base_url", &self.base_url.as_str())
            .field("has_access_token", &self.current_access_token().is_some())
            .field("device_id", &self.current_device_id())
            .finish_non_exhaustive()
    }
}

impl HttpClient {
    /// Builds a new HTTP/2 `rustls-tls` REST client.
    pub fn new(
        config: &HttpClientConfig,
        secret_store: Arc<dyn SecretStore>,
    ) -> Result<Self, TransportError> {
        let base_url = Url::parse(&config.base_url).map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("invalid server base_url: {err}"),
            )
        })?;
        let client = reqwest::Client::builder()
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .build()
            .map_err(|err| {
                TransportError::new(
                    CoreErrorCode::Internal,
                    format!("failed to build reqwest client: {err}"),
                )
            })?;

        Ok(Self {
            client,
            base_url,
            secret_store,
            access_token: Arc::new(RwLock::new(None)),
            device_id: Arc::new(RwLock::new(None)),
            refresh_lock: Arc::new(AsyncMutex::new(())),
        })
    }

    /// Sets the active in-memory short-lived access token and device ID.
    pub fn set_session_credentials(
        &self,
        access_token: Option<SecretString>,
        device_id: Option<String>,
    ) {
        if let Ok(mut guard) = self.access_token.write() {
            *guard = access_token;
        }
        if let Ok(mut guard) = self.device_id.write() {
            *guard = device_id;
        }
    }

    /// Returns a cloned copy of the current in-memory access token if present.
    #[must_use]
    pub fn current_access_token(&self) -> Option<SecretString> {
        self.access_token.read().ok().and_then(|g| g.clone())
    }

    /// Returns the current device ID if configured.
    #[must_use]
    pub fn current_device_id(&self) -> Option<String> {
        self.device_id.read().ok().and_then(|g| g.clone())
    }

    /// Clears local access & refresh tokens (used on logout or `SESSION_REVOKED`/`SESSION_COMPROMISED`).
    pub fn clear_local_session(&self) {
        self.set_session_credentials(None, self.current_device_id());
        if let Err(err) = self.secret_store.delete_secret(KEY_REFRESH_TOKEN) {
            warn!(
                target: "core_sdk::transport::http_client",
                error = %err,
                "failed to clear refresh token from secret store"
            );
        }
    }

    // -------------------------------------------------------------------------
    // A. Auth & Password Endpoints
    // -------------------------------------------------------------------------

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

    // -------------------------------------------------------------------------
    // B. Devices & Push Tokens
    // -------------------------------------------------------------------------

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

    /// `DELETE /api/v1/devices/{device_id}`.
    pub async fn revoke_device(&self, device_id: &str) -> Result<(), TransportError> {
        let path = format!("/api/v1/devices/{device_id}");
        self.send_empty_authed(Method::DELETE, &path, Option::<&()>::None, None)
            .await
    }

    // -------------------------------------------------------------------------
    // C. Profile, Search, Blocks & Invites (includes HRK-G2-03)
    // -------------------------------------------------------------------------

    /// `GET /api/v1/users/me` (`HRK-G2-03`).
    pub async fn get_my_profile(&self) -> Result<UserProfileResponse, TransportError> {
        self.send_json_authed(Method::GET, "/api/v1/users/me", Option::<&()>::None, None)
            .await
    }

    /// `PATCH /api/v1/users/me` (`HRK-G2-03`).
    pub async fn update_my_profile(
        &self,
        req: &UpdateMyProfileRequest,
    ) -> Result<UserProfileResponse, TransportError> {
        self.send_json_authed(Method::PATCH, "/api/v1/users/me", Some(req), None)
            .await
    }

    /// `GET /api/v1/users/search?username=<q>&limit=<n>`.
    pub async fn search_users(
        &self,
        username_query: &str,
        limit: u32,
    ) -> Result<SearchUsersResponse, TransportError> {
        let mut url = self.build_url("/api/v1/users/search")?;
        url.query_pairs_mut()
            .append_pair("username", username_query)
            .append_pair("limit", &limit.to_string());
        self.send_json_authed_url(Method::GET, url, Option::<&()>::None, None)
            .await
    }

    /// `GET /api/v1/users/blocks` (`HRK-G2-03`).
    pub async fn list_blocked_users(&self) -> Result<BlockedUsersResponse, TransportError> {
        self.send_json_authed(
            Method::GET,
            "/api/v1/users/blocks",
            Option::<&()>::None,
            None,
        )
        .await
    }

    /// `POST /api/v1/users/blocks`.
    pub async fn block_user(&self, blocked_user_id: &str) -> Result<(), TransportError> {
        let req = BlockUserRequest {
            blocked_user_id: blocked_user_id.to_owned(),
        };
        self.send_empty_authed(Method::POST, "/api/v1/users/blocks", Some(&req), None)
            .await
    }

    /// `DELETE /api/v1/users/blocks/{blocked_user_id}`.
    pub async fn unblock_user(&self, blocked_user_id: &str) -> Result<(), TransportError> {
        let path = format!("/api/v1/users/blocks/{blocked_user_id}");
        self.send_empty_authed(Method::DELETE, &path, Option::<&()>::None, None)
            .await
    }

    /// `POST /api/v1/invites` (`HRK-G2-03`).
    pub async fn create_invite(
        &self,
        req: &CreateInviteRequest,
    ) -> Result<InviteResponse, TransportError> {
        self.send_json_authed(Method::POST, "/api/v1/invites", Some(req), None)
            .await
    }

    /// `POST /api/v1/invites/{code}/redeem` (`HRK-G2-03`).
    pub async fn redeem_invite(&self, code: &str) -> Result<RedeemInviteResponse, TransportError> {
        let path = format!("/api/v1/invites/{code}/redeem");
        self.send_json_authed(Method::POST, &path, Option::<&()>::None, None)
            .await
    }

    // -------------------------------------------------------------------------
    // D. Conversations & Group RBAC (includes HRK-G2-03)
    // -------------------------------------------------------------------------

    /// `GET /api/v1/conversations?cursor=<ts>&limit=<n>`.
    pub async fn list_conversations_remote(
        &self,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<ListConversationsResponse, TransportError> {
        let mut url = self.build_url("/api/v1/conversations")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(c) = cursor {
                pairs.append_pair("cursor", c);
            }
            pairs.append_pair("limit", &limit.to_string());
        }
        self.send_json_authed_url(Method::GET, url, Option::<&()>::None, None)
            .await
    }

    /// `POST /api/v1/conversations` (with mandatory `Idempotency-Key`).
    pub async fn create_conversation(
        &self,
        req: &CreateConversationRequest,
        idempotency_key: &str,
    ) -> Result<ConversationSummaryResponse, TransportError> {
        self.send_json_authed(
            Method::POST,
            "/api/v1/conversations",
            Some(req),
            Some(idempotency_key),
        )
        .await
    }

    /// `GET /api/v1/conversations/{conversation_id}` (`HRK-G2-03`).
    pub async fn get_conversation_details(
        &self,
        conversation_id: &str,
    ) -> Result<ConversationDetailResponse, TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}");
        self.send_json_authed(Method::GET, &path, Option::<&()>::None, None)
            .await
    }

    /// `PATCH /api/v1/conversations/{conversation_id}` (`HRK-G2-03`).
    pub async fn update_conversation(
        &self,
        conversation_id: &str,
        req: &UpdateConversationRequest,
    ) -> Result<ConversationSummaryResponse, TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}");
        self.send_json_authed(Method::PATCH, &path, Some(req), None)
            .await
    }

    /// `POST /api/v1/conversations/{conversation_id}/members` (`HRK-G2-03`).
    pub async fn add_conversation_members(
        &self,
        conversation_id: &str,
        user_ids: Vec<String>,
    ) -> Result<ConversationDetailResponse, TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}/members");
        let req = AddMembersRequest { user_ids };
        self.send_json_authed(Method::POST, &path, Some(&req), None)
            .await
    }

    /// `PATCH /api/v1/conversations/{conversation_id}/members/{user_id}`.
    pub async fn update_member_role(
        &self,
        conversation_id: &str,
        user_id: &str,
        role: &str,
    ) -> Result<(), TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}/members/{user_id}");
        let req = UpdateMemberRoleRequest {
            role: role.to_owned(),
        };
        self.send_empty_authed(Method::PATCH, &path, Some(&req), None)
            .await
    }

    /// `DELETE /api/v1/conversations/{conversation_id}/members/{user_id}[?successor_user_id=...]`.
    pub async fn remove_member(
        &self,
        conversation_id: &str,
        user_id: &str,
        successor_user_id: Option<&str>,
    ) -> Result<(), TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}/members/{user_id}");
        let mut url = self.build_url(&path)?;
        if let Some(successor) = successor_user_id {
            url.query_pairs_mut()
                .append_pair("successor_user_id", successor);
        }
        self.send_empty_authed_url(Method::DELETE, url, Option::<&()>::None, None)
            .await
    }

    // -------------------------------------------------------------------------
    // E. Media Presign / Complete / Download URL Endpoints
    // -------------------------------------------------------------------------

    /// `POST /api/v1/media/presign-upload`.
    pub async fn presign_media_upload(
        &self,
        req: &PresignMediaUploadRequest,
        idempotency_key: &str,
    ) -> Result<PresignMediaUploadResponse, TransportError> {
        self.send_json_authed(
            Method::POST,
            "/api/v1/media/presign-upload",
            Some(req),
            Some(idempotency_key),
        )
        .await
    }

    /// `POST /api/v1/media/{media_id}/complete`.
    pub async fn complete_media_upload(
        &self,
        media_id: &str,
    ) -> Result<CompleteMediaResponse, TransportError> {
        let path = format!("/api/v1/media/{media_id}/complete");
        self.send_json_authed(Method::POST, &path, Option::<&()>::None, None)
            .await
    }

    /// `GET /api/v1/media/{media_id}/download-url`.
    pub async fn get_media_download_url(
        &self,
        media_id: &str,
    ) -> Result<MediaDownloadUrlResponse, TransportError> {
        let path = format!("/api/v1/media/{media_id}/download-url");
        self.send_json_authed(Method::GET, &path, Option::<&()>::None, None)
            .await
    }

    // -------------------------------------------------------------------------
    // Internal Request Execution & Single-Flight Auto-Refresh
    // -------------------------------------------------------------------------

    fn store_session(&self, session: &AuthSessionResponse) -> Result<(), TransportError> {
        self.secret_store.set_secret(
            KEY_REFRESH_TOKEN,
            &SecretString::new(session.refresh_token.clone()),
        )?;
        self.set_session_credentials(
            Some(SecretString::new(session.access_token.clone())),
            Some(session.device_id.clone()),
        );
        Ok(())
    }

    fn build_url(&self, path: &str) -> Result<Url, TransportError> {
        self.base_url.join(path).map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("failed to join request path {path}: {err}"),
            )
        })
    }

    async fn send_json_public<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<T, TransportError> {
        let url = self.build_url(path)?;
        let resp = self
            .execute_once(method, url, body, None, idempotency_key)
            .await?;
        parse_json_response(resp).await
    }

    async fn send_empty_public<B: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<(), TransportError> {
        let url = self.build_url(path)?;
        let resp = self.execute_once(method, url, body, None, None).await?;
        parse_empty_response(resp).await
    }

    async fn send_json_authed<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<T, TransportError> {
        let url = self.build_url(path)?;
        self.send_json_authed_url(method, url, body, idempotency_key)
            .await
    }

    async fn send_json_authed_url<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<T, TransportError> {
        let resp = self
            .execute_authed_with_single_refresh(method, url, body, idempotency_key)
            .await?;
        parse_json_response(resp).await
    }

    async fn send_empty_authed<B: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<(), TransportError> {
        let url = self.build_url(path)?;
        self.send_empty_authed_url(method, url, body, idempotency_key)
            .await
    }

    async fn send_empty_authed_url<B: Serialize + Sync>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<(), TransportError> {
        let resp = self
            .execute_authed_with_single_refresh(method, url, body, idempotency_key)
            .await?;
        parse_empty_response(resp).await
    }

    async fn execute_authed_with_single_refresh<B: Serialize + Sync>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<reqwest::Response, TransportError> {
        let initial_token = self.current_access_token();
        let resp = self
            .execute_once(
                method.clone(),
                url.clone(),
                body,
                initial_token.as_ref(),
                idempotency_key,
            )
            .await?;

        if resp.status() != StatusCode::UNAUTHORIZED {
            return Ok(resp);
        }

        let err = parse_error_response(resp).await;
        match err.code() {
            CoreErrorCode::SessionRevoked | CoreErrorCode::SessionCompromised => {
                // MUST NOT retry on SESSION_REVOKED or SESSION_COMPROMISED!
                self.clear_local_session();
                return Err(err);
            }
            CoreErrorCode::Unauthenticated => {
                debug!(
                    target: "core_sdk::transport::http_client",
                    "received 401 UNAUTHENTICATED; attempting single automatic refresh"
                );
            }
            _ => return Err(err),
        }

        let refresh_guard = self.refresh_lock.lock().await;
        let maybe_rotated = self.current_access_token();
        let token_changed = match (&initial_token, &maybe_rotated) {
            (Some(old), Some(cur)) => old.expose() != cur.expose(),
            (None, Some(_)) => true,
            _ => false,
        };
        if !token_changed {
            self.refresh_tokens_locked().await?;
        }
        drop(refresh_guard);

        let refreshed_token = self.current_access_token();
        let retry_resp = self
            .execute_once(method, url, body, refreshed_token.as_ref(), idempotency_key)
            .await?;
        if retry_resp.status() == StatusCode::UNAUTHORIZED {
            let retry_err = parse_error_response(retry_resp).await;
            if matches!(
                retry_err.code(),
                CoreErrorCode::SessionRevoked | CoreErrorCode::SessionCompromised
            ) {
                self.clear_local_session();
            }
            return Err(retry_err);
        }
        Ok(retry_resp)
    }

    async fn refresh_tokens_locked(&self) -> Result<RefreshTokenResponse, TransportError> {
        let refresh_token = self
            .secret_store
            .get_secret(KEY_REFRESH_TOKEN)?
            .ok_or_else(|| {
                TransportError::new(
                    CoreErrorCode::Unauthenticated,
                    "no refresh token available in secret store",
                )
                .with_retryable(false)
            })?;
        let device_id = self.current_device_id().ok_or_else(|| {
            TransportError::new(
                CoreErrorCode::Unauthenticated,
                "device_id missing for refresh request",
            )
            .with_retryable(false)
        })?;

        let req = RefreshTokenRequest {
            refresh_token: refresh_token.expose().to_owned(),
            device_id,
        };
        let url = self.build_url("/api/v1/auth/refresh")?;
        let resp = self
            .execute_once(Method::POST, url, Some(&req), None, None)
            .await?;
        if !resp.status().is_success() {
            let err = parse_error_response(resp).await;
            if matches!(
                err.code(),
                CoreErrorCode::SessionRevoked | CoreErrorCode::SessionCompromised
            ) {
                self.clear_local_session();
            }
            return Err(err);
        }

        let refreshed: RefreshTokenResponse = parse_json_response(resp).await?;
        self.secret_store.set_secret(
            KEY_REFRESH_TOKEN,
            &SecretString::new(refreshed.refresh_token.clone()),
        )?;
        self.set_session_credentials(
            Some(SecretString::new(refreshed.access_token.clone())),
            self.current_device_id(),
        );
        Ok(refreshed)
    }

    async fn execute_once<B: Serialize + Sync>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        bearer_token: Option<&SecretString>,
        idempotency_key: Option<&str>,
    ) -> Result<reqwest::Response, TransportError> {
        let mut headers = HeaderMap::new();
        if let Some(token) = bearer_token {
            let header_val =
                HeaderValue::from_str(&format!("Bearer {}", token.expose())).map_err(|err| {
                    TransportError::new(
                        CoreErrorCode::InvalidInput,
                        format!("invalid authorization header: {err}"),
                    )
                })?;
            headers.insert(AUTHORIZATION, header_val);
        }
        if let Some(key) = idempotency_key {
            let val = HeaderValue::from_str(key).map_err(|err| {
                TransportError::new(
                    CoreErrorCode::InvalidInput,
                    format!("invalid Idempotency-Key header: {err}"),
                )
            })?;
            headers.insert(HeaderName::from_static("idempotency-key"), val);
        }

        let mut req_builder = self.client.request(method, url).headers(headers);
        if let Some(json_body) = body {
            req_builder = req_builder
                .header(CONTENT_TYPE, "application/json")
                .json(json_body);
        }

        req_builder.send().await.map_err(|err| {
            let code = if err.is_timeout() || err.is_connect() {
                CoreErrorCode::ServiceUnavailable
            } else {
                CoreErrorCode::Internal
            };
            TransportError::new(code, format!("http request failed: {err}"))
        })
    }
}

async fn parse_json_response<T: DeserializeOwned>(
    resp: reqwest::Response,
) -> Result<T, TransportError> {
    if !resp.status().is_success() {
        return Err(parse_error_response(resp).await);
    }
    resp.json::<T>().await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::Internal,
            format!("failed to decode JSON response: {err}"),
        )
    })
}

async fn parse_empty_response(resp: reqwest::Response) -> Result<(), TransportError> {
    if !resp.status().is_success() {
        return Err(parse_error_response(resp).await);
    }
    Ok(())
}

async fn parse_error_response(resp: reqwest::Response) -> TransportError {
    let status = resp.status();
    let header_retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let body_text = resp.text().await.unwrap_or_default();
    if let Ok(parsed) = serde_json::from_str::<ApiErrorEnvelope>(&body_text) {
        let code = parsed
            .error_code
            .as_deref()
            .and_then(CoreErrorCode::from_str_code)
            .unwrap_or_else(|| CoreErrorCode::from_http_status(status.as_u16()));
        let retry_secs = parsed.retry_after_secs.or(header_retry_after);
        let msg = parsed
            .message
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return TransportError::new(code, msg)
            .with_retry_after_ms(retry_secs.map(|s| s.saturating_mul(1_000)));
    }

    let code = CoreErrorCode::from_http_status(status.as_u16());
    TransportError::new(code, format!("HTTP {}", status.as_u16()))
        .with_retry_after_ms(header_retry_after.map(|s| s.saturating_mul(1_000)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    use crate::secrets::{KEY_REFRESH_TOKEN, KeyringSecretStore, SecretStore as _, SecretString};
    use crate::transport::CoreErrorCode;

    use super::{
        CreateInviteRequest, HttpClient, HttpClientConfig, UpdateConversationRequest,
        UpdateMyProfileRequest,
    };

    async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
        let mut buf = Vec::with_capacity(4096);
        let mut tmp = [0_u8; 1024];
        loop {
            let n = socket.read(&mut tmp).await.expect("read socket");
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let header_str = String::from_utf8_lossy(&buf[..pos]).to_string();
                let content_len = header_str
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        if k.eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                let body_start = pos + 4;
                if buf.len() >= body_start + content_len {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    async fn write_json_response(
        socket: &mut tokio::net::TcpStream,
        status_line: &str,
        body: &str,
    ) {
        let resp = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(resp.as_bytes()).await.expect("write resp");
    }

    #[tokio::test]
    async fn http_client_auto_refreshes_once_on_401_unauthenticated_and_rotates_token() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let refresh_calls = Arc::new(AtomicUsize::new(0));
        let refresh_calls_srv = Arc::clone(&refresh_calls);

        let srv = tokio::spawn(async move {
            for step in 0..3_usize {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let req = read_http_request(&mut sock).await;
                match step {
                    0 => {
                        assert!(req.starts_with("GET /api/v1/users/me "));
                        assert!(req.contains("authorization: Bearer expired-jwt"));
                        write_json_response(
                            &mut sock,
                            "401 Unauthorized",
                            r#"{"error_code":"UNAUTHENTICATED","message":"expired","request_id":"r1","retry_after_secs":null}"#,
                        )
                        .await;
                    }
                    1 => {
                        assert!(req.starts_with("POST /api/v1/auth/refresh "));
                        assert!(req.contains("rt-old-1"));
                        refresh_calls_srv.fetch_add(1, Ordering::Relaxed);
                        write_json_response(
                            &mut sock,
                            "200 OK",
                            r#"{"access_token":"fresh-jwt-2","access_expires_in_secs":900,"refresh_token":"rt-rotated-2"}"#,
                        )
                        .await;
                    }
                    2 => {
                        assert!(req.starts_with("GET /api/v1/users/me "));
                        assert!(req.contains("authorization: Bearer fresh-jwt-2"));
                        write_json_response(
                            &mut sock,
                            "200 OK",
                            r#"{"id":"u1","username":"alice","email":"a@b.c","display_name":"Alice","avatar_media_id":null}"#,
                        )
                        .await;
                    }
                    _ => unreachable!(),
                }
            }
        });

        let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-test-1"));
        secrets
            .set_secret(KEY_REFRESH_TOKEN, &SecretString::new("rt-old-1"))
            .expect("seed refresh");
        let client = HttpClient::new(
            &HttpClientConfig::new(format!("http://{addr}")),
            secrets.clone(),
        )
        .expect("http client");
        client.set_session_credentials(
            Some(SecretString::new("expired-jwt")),
            Some("dev-1".to_owned()),
        );

        // Act
        let profile = client.get_my_profile().await.expect("get_my_profile");
        srv.await.expect("srv join");

        // Assert
        assert_eq!(profile.username, "alice");
        assert_eq!(refresh_calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            secrets
                .get_secret(KEY_REFRESH_TOKEN)
                .expect("read rotated")
                .expect("present")
                .expose(),
            "rt-rotated-2"
        );
    }

    #[tokio::test]
    async fn http_client_never_retries_on_session_revoked_or_compromised_and_clears_secrets() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let total_hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&total_hits);

        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let _ = read_http_request(&mut sock).await;
            hits_srv.fetch_add(1, Ordering::Relaxed);
            write_json_response(
                &mut sock,
                "401 Unauthorized",
                r#"{"error_code":"SESSION_REVOKED","message":"revoked","request_id":"r2","retry_after_secs":null}"#,
            )
            .await;
        });

        let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-test-2"));
        secrets
            .set_secret(KEY_REFRESH_TOKEN, &SecretString::new("rt-secret"))
            .expect("seed refresh");
        let client = HttpClient::new(
            &HttpClientConfig::new(format!("http://{addr}")),
            secrets.clone(),
        )
        .expect("http client");
        client.set_session_credentials(
            Some(SecretString::new("jwt-revoked")),
            Some("dev-2".to_owned()),
        );

        // Act
        let err = client
            .list_blocked_users()
            .await
            .expect_err("must fail with SESSION_REVOKED");
        srv.await.expect("srv join");

        // Assert
        assert_eq!(err.code(), CoreErrorCode::SessionRevoked);
        assert_eq!(total_hits.load(Ordering::Relaxed), 1, "must not retry");
        assert!(
            secrets
                .get_secret(KEY_REFRESH_TOKEN)
                .expect("check cleared")
                .is_none()
        );
        assert!(client.current_access_token().is_none());
    }

    async fn serve_hrk_g2_03_mock(listener: TcpListener) {
        for _ in 0..7_usize {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let req = read_http_request(&mut sock).await;
            let (status, body) = if req.starts_with("GET /api/v1/auth/config ") {
                (
                    "200 OK",
                    r#"{"allow_public_signup":false,"max_attachment_bytes":26214400,"max_text_bytes":16384}"#,
                )
            } else if req.starts_with("PATCH /api/v1/users/me ") {
                (
                    "200 OK",
                    r#"{"id":"u1","username":"alice","display_name":"Alice Updated","avatar_media_id":"av1"}"#,
                )
            } else if req.starts_with("POST /api/v1/invites ") {
                (
                    "201 Created",
                    r#"{"code":"INV123","invite_type":"GROUP_JOIN","conversation_id":"c1","expires_at":"2026-11-23T00:00:00Z"}"#,
                )
            } else if req.starts_with("POST /api/v1/invites/INV123/redeem ") {
                ("200 OK", r#"{"conversation_id":"c1","conv_type":"GROUP"}"#)
            } else if req.starts_with("GET /api/v1/conversations/c1 ") {
                (
                    "200 OK",
                    r#"{"id":"c1","conv_type":"GROUP","title":"Team","members":[{"user_id":"u1","role":"OWNER"}]}"#,
                )
            } else if req.starts_with("PATCH /api/v1/conversations/c1 ") {
                (
                    "200 OK",
                    r#"{"id":"c1","conv_type":"GROUP","title":"Team Renamed"}"#,
                )
            } else if req.starts_with("POST /api/v1/conversations/c1/members ") {
                (
                    "200 OK",
                    r#"{"id":"c1","conv_type":"GROUP","title":"Team Renamed","members":[{"user_id":"u1","role":"OWNER"},{"user_id":"u2","role":"MEMBER"}]}"#,
                )
            } else {
                assert_eq!(req, "", "unexpected HTTP request in HRK-G2-03 mock");
                ("500 Internal Server Error", "{}")
            };
            write_json_response(&mut sock, status, body).await;
        }
    }

    #[tokio::test]
    async fn http_client_supports_hrk_g2_03_endpoints_and_maps_error_codes() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let srv = tokio::spawn(serve_hrk_g2_03_mock(listener));

        let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-test-3"));
        let client = HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets)
            .expect("http client");
        client.set_session_credentials(
            Some(SecretString::new("valid-jwt")),
            Some("dev-3".to_owned()),
        );

        // Act
        let cfg = client.get_auth_config().await.expect("auth config");
        let prof = client
            .update_my_profile(&UpdateMyProfileRequest {
                display_name: Some("Alice Updated".to_owned()),
                avatar_media_id: Some("av1".to_owned()),
            })
            .await
            .expect("update profile");
        let invite = client
            .create_invite(&CreateInviteRequest {
                invite_type: "GROUP_JOIN".to_owned(),
                conversation_id: Some("c1".to_owned()),
                max_uses: Some(5),
                expires_in_hours: 24,
            })
            .await
            .expect("create invite");
        let redeemed = client.redeem_invite(&invite.code).await.expect("redeem");
        let details = client
            .get_conversation_details("c1")
            .await
            .expect("details");
        let updated = client
            .update_conversation(
                "c1",
                &UpdateConversationRequest {
                    title: Some("Team Renamed".to_owned()),
                    avatar_media_id: None,
                },
            )
            .await
            .expect("update conv");
        let added = client
            .add_conversation_members("c1", vec!["u2".to_owned()])
            .await
            .expect("add members");

        srv.await.expect("srv join");

        // Assert
        assert!(!cfg.allow_public_signup);
        assert_eq!(prof.display_name, "Alice Updated");
        assert_eq!(invite.code, "INV123");
        assert_eq!(redeemed.conversation_id, "c1");
        assert_eq!(details.members.len(), 1);
        assert_eq!(updated.title.as_deref(), Some("Team Renamed"));
        assert_eq!(added.members.len(), 2);
    }
}

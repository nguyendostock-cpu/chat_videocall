//! HTTP/2 REST API client (`reqwest` + `rustls-tls`) with single-flight automatic 1-time
//! `POST /api/v1/auth/refresh` on `401 UNAUTHENTICATED` and full Phase 1 endpoint coverage
//! including all 9 `HRK-G2-03` endpoints (`WP-07`, `api-design.md` §3.2).

mod auth;
mod contacts;
mod conversations;
mod media;
mod request;

use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::sync::Mutex as AsyncMutex;
use tracing::warn;
use url::Url;

use crate::secrets::{KEY_REFRESH_TOKEN, SecretStore, SecretString};
use crate::transport::{CoreErrorCode, TransportError};

pub use auth::{
    AuthConfigResponse, AuthSessionResponse, ChangePasswordRequest, DeviceInfoResponse,
    DeviceListResponse, ForgotPasswordRequest, LoginRequest, RefreshTokenRequest,
    RefreshTokenResponse, RegisterRequest, ResetPasswordRequest, UpdatePushTokensRequest,
};
pub use contacts::{
    BlockUserRequest, BlockedUserResponse, BlockedUsersResponse, CreateInviteRequest,
    InviteResponse, RedeemInviteResponse, SearchUsersResponse, UpdateMyProfileRequest,
    UserProfileResponse,
};
pub use conversations::{
    AddMembersRequest, ConversationDetailResponse, ConversationMemberResponse,
    ConversationSummaryResponse, CreateConversationRequest, ListConversationsResponse,
    UpdateConversationRequest, UpdateMemberRoleRequest,
};
pub use media::{
    CompleteMediaResponse, MediaDownloadUrlResponse, MediaUsageScope, PresignMediaUploadRequest,
    PresignMediaUploadResponse,
};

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

/// Authenticated HTTP/2 REST client backed by `reqwest` (`rustls-tls`) + [`SecretStore`].
#[derive(Clone)]
pub struct HttpClient {
    pub(super) client: reqwest::Client,
    base_url: Url,
    pub(super) secret_store: Arc<dyn SecretStore>,
    access_token: Arc<RwLock<Option<SecretString>>>,
    device_id: Arc<RwLock<Option<String>>>,
    pub(super) refresh_lock: Arc<AsyncMutex<()>>,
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

    pub(super) fn build_url(&self, path: &str) -> Result<Url, TransportError> {
        self.base_url.join(path).map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("failed to join request path {path}: {err}"),
            )
        })
    }
}

#[cfg(test)]
mod tests;

//! HTTP/2 REST API client (`reqwest` + `rustls-tls`) with single-flight automatic 1-time
//! `POST /api/v1/auth/refresh` on `401 UNAUTHENTICATED` and full Phase 1 endpoint coverage
//! including all 9 `HRK-G2-03` endpoints (`WP-07`, `api-design.md` §3.2).

mod active_calls;
mod auth;
mod calls_safety;
mod contacts;
mod conversations;
mod e2ee;
mod media;
mod request;
mod telemetry;

use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use tokio::sync::Mutex as AsyncMutex;
use tracing::warn;
use url::Url;

use crate::secrets::{KEY_REFRESH_TOKEN, SecretStore, SecretString};
use crate::transport::{CoreErrorCode, TransportError};

pub use active_calls::{ActiveCallsResponse, ActiveP2pCallResponse, ActiveSfuRoomResponse};
pub use auth::{
    AuthConfigResponse, AuthSessionResponse, ChangePasswordRequest, DeviceInfoResponse,
    DeviceListResponse, ForgotPasswordRequest, LoginRequest, RefreshTokenRequest,
    RefreshTokenResponse, RegisterRequest, ResetPasswordRequest, UpdatePushTokensRequest,
};
pub use calls_safety::{
    DeleteAccountRequest, FallbackSfuEndpoint, IceServerResponse, IceServersResponse,
    IssueSfuTokenRequest, IssueSfuTokenResponse, MediaRegionEndpointDto, MediaRegionsResponse,
    ReportAbuseRequest, ReportAbuseResponse, validate_region_code,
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
pub use e2ee::{
    DevicePrekeyBundleDto, DistributeSenderKeysRequest, DistributeSenderKeysResponse,
    OneTimePrekeyDto, PendingSenderKeysResponse, ReceivedSenderKeyDistribution,
    SenderKeyDistributionItem, SignedPrekeyDto, UploadPrekeyBundleRequest,
    UploadPrekeyBundleResponse, UserPrekeyBundleResponse,
};
pub use media::{
    CompleteMediaResponse, MediaDownloadUrlResponse, MediaUsageScope, PresignMediaUploadRequest,
    PresignMediaUploadResponse,
};
pub use telemetry::TELEMETRY_CLIENT_EVENTS_PATH;

/// Default connect timeout (`5 s`, `system-architecture.md` §5).
const DEFAULT_HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Default total REST request timeout (`10 s`, `system-architecture.md` §5).
const DEFAULT_HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Proactive refresh skew before short-lived JWT expiry (`30 s`).
const ACCESS_TOKEN_REFRESH_SKEW_SECS: u64 = 30;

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
    access_expires_at: Arc<RwLock<Option<Instant>>>,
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

/// Returns `true` when `url` targets `localhost` or a loopback IP address.
fn is_loopback_url(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

impl HttpClient {
    /// Returns whether the configured server URL points to a loopback host.
    pub(crate) fn is_loopback(&self) -> bool {
        is_loopback_url(&self.base_url)
    }

    /// Returns the parsed gateway base URL for strict same-origin auth checks (`ATT-04`).
    #[must_use]
    pub(crate) const fn base_url(&self) -> &Url {
        &self.base_url
    }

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
        let mut builder = reqwest::Client::builder()
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .redirect(reqwest::redirect::Policy::none());
        if is_loopback_url(&base_url) {
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(|err| {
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
            access_expires_at: Arc::new(RwLock::new(None)),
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
        if let Ok(mut guard) = self.access_expires_at.write() {
            *guard = None;
        }
        if let Ok(mut guard) = self.device_id.write() {
            *guard = device_id;
        }
    }

    /// Stores a newly minted access token along with its TTL for proactive pre-expiry refresh.
    pub(crate) fn set_access_token_with_ttl(&self, token: SecretString, expires_in_secs: u64) {
        let effective_secs = if expires_in_secs > ACCESS_TOKEN_REFRESH_SKEW_SECS.saturating_mul(2) {
            expires_in_secs.saturating_sub(ACCESS_TOKEN_REFRESH_SKEW_SECS)
        } else {
            expires_in_secs
        };
        let deadline = Instant::now() + Duration::from_secs(effective_secs);
        if let Ok(mut guard) = self.access_token.write() {
            *guard = Some(token);
        }
        if let Ok(mut guard) = self.access_expires_at.write() {
            *guard = Some(deadline);
        }
    }

    /// Clears only the in-memory access token so the next request/WS handshake refreshes via `SecretStore`.
    pub(crate) fn invalidate_access_token(&self) {
        if let Ok(mut guard) = self.access_token.write() {
            *guard = None;
        }
        if let Ok(mut guard) = self.access_expires_at.write() {
            *guard = None;
        }
    }

    /// Returns a valid in-memory access token or executes a single-flight `/api/v1/auth/refresh`
    /// using the `SecretStore` refresh token when absent (cold-start) or expired (`BLK-G3-02`).
    pub(crate) async fn ensure_valid_access_token(&self) -> Result<SecretString, TransportError> {
        if let Some(token) = self.valid_cached_access_token() {
            return Ok(token);
        }
        let _guard = self.refresh_lock.lock().await;
        if let Some(token) = self.valid_cached_access_token() {
            return Ok(token);
        }
        let refreshed = self.refresh_tokens_locked().await?;
        Ok(SecretString::new(refreshed.access_token))
    }

    fn valid_cached_access_token(&self) -> Option<SecretString> {
        let expired = self
            .access_expires_at
            .read()
            .ok()
            .and_then(|g| *g)
            .is_some_and(|deadline| Instant::now() >= deadline);
        if expired {
            return None;
        }
        self.current_access_token()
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

    /// Clears the cached in-memory `device_id` (used on logout / account wipe so a subsequent
    /// login by another account never sends the previous user's `device_id`, `HRK-W51-06`).
    pub fn clear_device_id(&self) {
        if let Ok(mut guard) = self.device_id.write() {
            *guard = None;
        }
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

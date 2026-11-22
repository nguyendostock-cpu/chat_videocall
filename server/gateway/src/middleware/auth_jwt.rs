//! Ed25519 (`Algorithm::EdDSA`-only) JWT middleware, `revoked_sessions` 0ms guard (`moka`),
//! `AuthPrincipal` Axum extractor, and unified JSON [`HttpError`] envelope (`WP-02`, `ADR-004`).

use std::sync::Arc;

use axum::Json;
use axum::extract::{FromRef, FromRequestParts, Request, State};
use axum::http::header::{AUTHORIZATION, RETRY_AFTER};
use axum::http::request::Parts;
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use metrics::counter;
use sqlx::PgPool;
use tracing::info;
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::error::{AppError, ErrorCode};
use chat_common::security::{Ed25519JwtCodec, Redacted};

use crate::ws::session::{MokaSessionRevocationCache, SessionRevocationChecker};

/// Canonical header name for request correlation IDs (`api-design.md` §3.1).
pub static X_REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

/// Correlation identifier extracted from `X-Request-Id` or generated as `UUIDv7`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId(pub String);

impl RequestId {
    /// Extracts an incoming `X-Request-Id` header or generates a fresh `UUIDv7` string.
    #[must_use]
    pub fn from_headers(headers: &axum::http::HeaderMap) -> Self {
        if let Some(raw) = headers
            .get(&X_REQUEST_ID_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 128)
        {
            return Self(raw.to_owned());
        }
        Self(Uuid::now_v7().to_string())
    }
}

/// Authenticated caller identity extracted from a verified Ed25519 JWT and validated
/// against `revoked_sessions` (`moka` RAM cache, 0ms blind window).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthPrincipal {
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub session_ver: u32,
}

/// Unified HTTP error wrapper mapping [`AppError`] to the JSON error envelope (`api-design.md` §3.1).
#[derive(Debug)]
pub struct HttpError {
    pub error: AppError,
    pub request_id: String,
}

impl HttpError {
    /// Wraps an [`AppError`] with an explicit correlation `request_id`.
    #[must_use]
    pub fn with_request_id(error: AppError, request_id: impl Into<String>) -> Self {
        Self {
            error,
            request_id: request_id.into(),
        }
    }
}

impl From<AppError> for HttpError {
    fn from(error: AppError) -> Self {
        Self {
            error,
            request_id: Uuid::now_v7().to_string(),
        }
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        let status = self.error.http_status();
        let retry_after = self.error.retry_after_secs();
        let body = self.error.to_error_response(self.request_id.clone());

        let mut response = (status, Json(body)).into_response();
        if let Ok(req_val) = HeaderValue::from_str(&self.request_id) {
            response
                .headers_mut()
                .insert(X_REQUEST_ID_HEADER.clone(), req_val);
        }
        if let Some(secs) = retry_after
            && let Ok(retry_val) = HeaderValue::from_str(&secs.to_string())
        {
            response.headers_mut().insert(RETRY_AFTER, retry_val);
        }
        response
    }
}

/// Shared authentication & `revoked_sessions` state wired into `WP-06` and `WP-09`.
///
/// Holds the exact same [`MokaSessionRevocationCache`] instance as `ws::session::WsSessionDeps`
/// so revoking a device invalidates both HTTP REST and Binary WebSocket in `0 ms`.
#[derive(Debug, Clone)]
pub struct AuthJwtState {
    pub jwt_codec: Arc<Ed25519JwtCodec>,
    pub revoked_sessions: Arc<MokaSessionRevocationCache>,
    pub clock: Arc<dyn Clock>,
}

impl AuthJwtState {
    /// Constructs a new [`AuthJwtState`] sharing `revoked_sessions` with the WebSocket hub.
    #[must_use]
    pub fn new(
        jwt_codec: Arc<Ed25519JwtCodec>,
        revoked_sessions: Arc<MokaSessionRevocationCache>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            jwt_codec,
            revoked_sessions,
            clock,
        }
    }

    /// Returns a trait-object handle for `ws::session::WsSessionDeps`.
    #[must_use]
    pub fn revocation_checker(&self) -> Arc<dyn SessionRevocationChecker> {
        Arc::clone(&self.revoked_sessions) as Arc<dyn SessionRevocationChecker>
    }

    /// Marks `(device_id, session_ver)` revoked immediately in `moka` RAM cache (TTL 15m).
    pub fn mark_revoked(&self, device_id: Uuid, session_ver: u32) {
        self.revoked_sessions.mark_revoked(device_id, session_ver);
    }

    /// Checks in O(1) (~100 ns) whether `(device_id, session_ver)` is revoked.
    #[must_use]
    pub fn is_revoked(&self, device_id: Uuid, session_ver: u32) -> bool {
        self.revoked_sessions
            .is_session_revoked(device_id, session_ver)
    }

    /// Hydrates the in-memory `moka` `revoked_sessions` cache on startup from `PostgreSQL`
    /// `revoked_device_events WHERE expires_at > NOW()` so revocations survive process restarts.
    pub async fn hydrate_from_db(&self, pool: &PgPool) -> Result<usize, AppError> {
        let rows: Vec<(Uuid, i32)> = sqlx::query_as(
            "SELECT device_id, revoked_session_ver
             FROM revoked_device_events
             WHERE expires_at > NOW()",
        )
        .fetch_all(pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let mut loaded = 0_usize;
        for (device_id, raw_sver) in rows {
            if let Ok(sver) = u32::try_from(raw_sver) {
                self.revoked_sessions.mark_revoked(device_id, sver);
                loaded = loaded.saturating_add(1);
            }
        }

        info!(
            service = "gateway",
            hydrated_revocations = loaded,
            "hydrated revoked_sessions moka cache from PostgreSQL"
        );
        Ok(loaded)
    }

    /// Extracts and verifies an `Authorization: Bearer <jwt>` header value.
    pub fn authenticate_bearer(
        &self,
        auth_header: Option<&str>,
    ) -> Result<AuthPrincipal, AppError> {
        let header = auth_header.ok_or(AppError::Auth {
            code: ErrorCode::Unauthenticated,
        })?;
        let token = header
            .strip_prefix("Bearer ")
            .or_else(|| header.strip_prefix("bearer "))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(AppError::Auth {
                code: ErrorCode::Unauthenticated,
            })?;

        self.authenticate_token(token)
    }

    /// Verifies a raw JWT string strictly with `Algorithm::EdDSA` and checks `revoked_sessions`.
    pub fn authenticate_token(&self, raw_token: &str) -> Result<AuthPrincipal, AppError> {
        let redacted = Redacted::new(raw_token.to_owned());
        let claims = self
            .jwt_codec
            .verify_access_token(redacted.expose(), self.clock.now_unix_secs())?;
        drop(redacted);

        if self.is_revoked(claims.did, claims.sver) {
            counter!("http_revoked_session_blocked_total").increment(1);
            return Err(AppError::Auth {
                code: ErrorCode::SessionRevoked,
            });
        }

        Ok(AuthPrincipal {
            user_id: claims.sub,
            device_id: claims.did,
            session_ver: claims.sver,
        })
    }
}

impl SessionRevocationChecker for AuthJwtState {
    fn is_session_revoked(&self, device_id: Uuid, session_ver: u32) -> bool {
        self.is_revoked(device_id, session_ver)
    }
}

/// Axum middleware enforcing `Ed25519JwtAuthLayer` + `RevokedSessionGuardLayer` on protected
/// route groups (`api-design.md` §3.1) and caching [`AuthPrincipal`] in request extensions.
pub async fn auth_jwt_middleware(
    State(jwt_state): State<AuthJwtState>,
    mut req: Request,
    next: Next,
) -> Result<Response, HttpError> {
    let req_id = RequestId::from_headers(req.headers());
    let auth_header = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|val| val.to_str().ok());

    let principal = jwt_state
        .authenticate_bearer(auth_header)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    req.extensions_mut().insert(principal);
    req.extensions_mut().insert(req_id);
    Ok(next.run(req).await)
}

impl<S> FromRequestParts<S> for AuthPrincipal
where
    S: Send + Sync,
    AuthJwtState: FromRef<S>,
{
    type Rejection = HttpError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        if let Some(principal) = parts.extensions.get::<Self>().copied() {
            return Ok(principal);
        }

        let req_id = RequestId::from_headers(&parts.headers);
        let jwt_state = AuthJwtState::from_ref(state);
        let auth_header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|val| val.to_str().ok());

        jwt_state
            .authenticate_bearer(auth_header)
            .map_err(|err| HttpError::with_request_id(err, req_id.0))
    }
}

impl<S> FromRequestParts<S> for RequestId
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if let Some(existing) = parts.extensions.get::<Self>().cloned() {
            return Ok(existing);
        }
        Ok(Self::from_headers(&parts.headers))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use axum::middleware;
    use axum::routing::get;
    use chrono::{TimeZone, Utc};
    use serde_json::Value;
    use tower::ServiceExt as _;
    use uuid::Uuid;

    use chat_common::clock::{Clock as _, FixedClock};
    use chat_common::error::ErrorCode;
    use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};

    use super::{AuthJwtState, AuthPrincipal, auth_jwt_middleware};
    use crate::ws::session::MokaSessionRevocationCache;

    fn test_jwt_state() -> AuthJwtState {
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let clock = Arc::new(FixedClock::new(start));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [11_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let cache = Arc::new(MokaSessionRevocationCache::default());
        AuthJwtState::new(codec, cache, clock)
    }

    async fn protected_handler(principal: AuthPrincipal) -> String {
        format!("{}:{}", principal.user_id, principal.device_id)
    }

    #[tokio::test]
    async fn revoked_session_blocks_http_rest_immediately_with_401_session_revoked() {
        // Arrange
        let jwt_state = test_jwt_state();
        let user_id = Uuid::now_v7();
        let device_id = Uuid::now_v7();
        let token = jwt_state
            .jwt_codec
            .issue_access_token(
                user_id,
                device_id,
                1,
                jwt_state.clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .unwrap();

        let app = Router::new()
            .route("/api/v1/protected", get(protected_handler))
            .layer(middleware::from_fn_with_state(
                jwt_state.clone(),
                auth_jwt_middleware,
            ))
            .with_state(jwt_state.clone());

        // Act 1: before revocation -> 200 OK
        let req_ok = Request::builder()
            .uri("/api/v1/protected")
            .header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
            .body(Body::empty())
            .unwrap();
        let response_ok = app.clone().oneshot(req_ok).await.unwrap();
        assert_eq!(response_ok.status(), StatusCode::OK);

        // Act 2: mark device session revoked -> 0ms blind window on HTTP REST
        jwt_state.mark_revoked(device_id, 1);
        let req_revoked = Request::builder()
            .uri("/api/v1/protected")
            .header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
            .header("x-request-id", "req-revoke-check")
            .body(Body::empty())
            .unwrap();
        let response_revoked = app.oneshot(req_revoked).await.unwrap();

        // Assert
        assert_eq!(response_revoked.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response_revoked.headers().get("x-request-id").unwrap(),
            "req-revoke-check"
        );
        let body_bytes = axum::body::to_bytes(response_revoked.into_body(), 16 * 1024)
            .await
            .unwrap();
        let json: Value = serde_json::from_slice(&body_bytes).unwrap();
        assert_eq!(json["error_code"], ErrorCode::SessionRevoked.as_str());
        assert_eq!(json["request_id"], "req-revoke-check");
    }

    #[tokio::test]
    async fn auth_extractor_works_directly_without_layer_and_rejects_expired_jwt() {
        // Arrange
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let clock = Arc::new(FixedClock::new(start));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [12_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let jwt_state = AuthJwtState::new(
            codec,
            Arc::new(MokaSessionRevocationCache::default()),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        );
        let token = jwt_state
            .jwt_codec
            .issue_access_token(
                Uuid::now_v7(),
                Uuid::now_v7(),
                1,
                clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .unwrap();
        let app = Router::new()
            .route("/api/v1/direct", get(protected_handler))
            .with_state(jwt_state);

        // Act: advance clock past 15-minute TTL
        clock.advance_secs(901);
        let req = Request::builder()
            .uri("/api/v1/direct")
            .header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();

        // Assert
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024)
            .await
            .unwrap();
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["error_code"], "UNAUTHENTICATED");
    }
}

//! HTTP handlers and router for `/api/v1/calls/*` (`US-018`, `US-037`, `WP-14`).

use std::sync::Arc;

use axum::extract::{FromRef, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};

use chat_common::clock::Clock;
use chat_common::config::TurnServerConfig;

use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};

use super::domain::build_ice_servers_response;

/// Shared state for `/api/v1/calls/*` routes.
#[derive(Debug, Clone)]
pub struct CallsState {
    pub turn_config: Arc<TurnServerConfig>,
    pub rate_limiter: Arc<RateLimitState>,
    pub clock: Arc<dyn Clock>,
}

impl CallsState {
    /// Creates [`CallsState`] from TURN config, GCRA rate limiter, and clock.
    #[must_use]
    pub fn new(
        turn_config: Arc<TurnServerConfig>,
        rate_limiter: Arc<RateLimitState>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            turn_config,
            rate_limiter,
            clock,
        }
    }
}

/// `GET /api/v1/calls/ice-servers` (`<= 10/min/user` GCRA, `api-design.md` §3.2 F).
pub async fn get_ice_servers(
    State(state): State<CallsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::IceServersUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let payload = build_ice_servers_response(
        &state.turn_config,
        principal.user_id,
        state.clock.now_unix_secs(),
    )
    .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((StatusCode::OK, Json(payload)))
}

/// Mounts `GET /api/v1/calls/ice-servers`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    CallsState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new().route("/api/v1/calls/ice-servers", get(get_ice_servers))
}

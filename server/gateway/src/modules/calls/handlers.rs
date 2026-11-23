//! HTTP handlers and router for `/api/v1/calls/*` (`US-018`, `US-025`, `US-037`, `WP-14`, `WP-24`).

use std::sync::Arc;

use axum::extract::{FromRef, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use tracing::info;

use chat_common::clock::Clock;
use chat_common::config::{MAX_SFU_PARTICIPANTS_PER_ROOM, SfuConfig, TurnServerConfig};
use chat_common::error::AppError;
use chat_sfu_node::{SfuMediaBackend, SfuRoomSpec};

use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};

use super::domain::build_ice_servers_response;
use super::repo::CallMembershipChecker;
use super::sfu_token::{
    CallJoinTokenSigner, SignCallJoinTokenParams, is_room_id_scoped_to_conversation,
    validate_sfu_token_request,
};
use super::types::{IssueSfuTokenRequest, IssueSfuTokenResponse, ValidatedSfuTokenInput};

/// Shared state for `/api/v1/calls/*` routes.
#[derive(Debug, Clone)]
pub struct CallsState {
    pub turn_config: Arc<TurnServerConfig>,
    pub rate_limiter: Arc<RateLimitState>,
    pub clock: Arc<dyn Clock>,
    pub sfu_config: Arc<SfuConfig>,
    pub membership_checker: Option<Arc<dyn CallMembershipChecker>>,
    pub sfu_backend: Option<Arc<dyn SfuMediaBackend>>,
    pub join_token_signer: Option<Arc<CallJoinTokenSigner>>,
}

impl CallsState {
    /// Creates [`CallsState`] from TURN config, GCRA rate limiter, and clock.
    ///
    /// Preserves the Phase 2 constructor signature so Wave 1 compiles cleanly before `WP-28a`
    /// attaches SFU dependencies via [`Self::with_sfu`].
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
            sfu_config: Arc::new(SfuConfig::default()),
            membership_checker: None,
            sfu_backend: None,
            join_token_signer: None,
        }
    }

    /// Attaches Phase 3 SFU config, membership verifier, backend, and Ed25519 token signer.
    #[must_use]
    pub fn with_sfu(
        mut self,
        sfu_config: Arc<SfuConfig>,
        membership_checker: Arc<dyn CallMembershipChecker>,
        sfu_backend: Option<Arc<dyn SfuMediaBackend>>,
        join_token_signer: Arc<CallJoinTokenSigner>,
    ) -> Self {
        self.sfu_config = sfu_config;
        self.membership_checker = Some(membership_checker);
        self.sfu_backend = sfu_backend;
        self.join_token_signer = Some(join_token_signer);
        self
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

/// `POST /api/v1/calls/{call_id}/sfu-token` (`<= 20/min/user` GCRA, `US-025`, `api-design.md` §3.2 F).
pub async fn issue_sfu_token(
    State(state): State<CallsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(call_id): Path<String>,
    Json(body): Json<IssueSfuTokenRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::SfuTokenUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let resp = issue_sfu_token_inner(&state, principal, &call_id, &body)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    info!(
        service = "gateway",
        request_id = %req_id.0,
        room_id = %resp.room_id,
        expires_in_secs = resp.expires_in_secs,
        "issued SFU CallJoinToken"
    );

    Ok((StatusCode::OK, Json(resp)))
}

async fn issue_sfu_token_inner(
    state: &CallsState,
    principal: AuthPrincipal,
    raw_call_id: &str,
    body: &IssueSfuTokenRequest,
) -> Result<IssueSfuTokenResponse, AppError> {
    if !state.sfu_config.enabled {
        return Err(AppError::ExternalUnavailable {
            service: "sfu_node",
        });
    }
    let validated = validate_sfu_token_request(raw_call_id, body, &state.sfu_config)?;

    let checker = state
        .membership_checker
        .as_ref()
        .ok_or(AppError::ExternalUnavailable {
            service: "sfu_membership",
        })?;
    let signer = state
        .join_token_signer
        .as_ref()
        .ok_or(AppError::ExternalUnavailable {
            service: "sfu_token_signer",
        })?;

    let _membership = checker
        .verify_conversation_member(principal.user_id, validated.conversation_id)
        .await?;

    let now_unix_secs = state.clock.now_unix_secs();
    if let Some(ref backend) = state.sfu_backend {
        ensure_sfu_room_capacity(
            backend.as_ref(),
            &state.sfu_config,
            &validated,
            principal.user_id,
            now_unix_secs,
        )
        .await?;
    }

    let join_token = signer.sign_join_token(&SignCallJoinTokenParams {
        room_id: validated.room_id.clone(),
        user_id: principal.user_id,
        device_id: principal.device_id,
        can_publish: validated.can_publish,
        can_screen_share: validated.can_screen_share,
        now_unix_secs,
        ttl_secs: validated.ttl_secs,
    })?;

    Ok(IssueSfuTokenResponse {
        room_id: validated.room_id,
        sfu_endpoint: state.sfu_config.signaling_endpoint.clone(),
        call_join_token: join_token.expose().clone(),
        expires_in_secs: validated.ttl_secs,
    })
}

async fn ensure_sfu_room_capacity(
    backend: &dyn SfuMediaBackend,
    cfg: &SfuConfig,
    validated: &ValidatedSfuTokenInput,
    user_id: uuid::Uuid,
    now_unix_secs: i64,
) -> Result<(), AppError> {
    if backend.is_member_revoked(validated.conversation_id, user_id, now_unix_secs) {
        return Err(AppError::Forbidden);
    }
    let max_participants = cfg
        .max_participants_per_room
        .min(MAX_SFU_PARTICIPANTS_PER_ROOM);
    let rooms = backend.list_rooms().await.map_err(AppError::from)?;
    if let Some(existing) = rooms.iter().find(|r| r.room_id == validated.room_id) {
        if existing.conversation_id != validated.conversation_id {
            return Err(AppError::Forbidden);
        }
        if existing.participant_count >= usize::from(max_participants) {
            return Err(AppError::RoomCapacityReached);
        }
        return Ok(());
    }
    if validated.explicit_room_id
        && !is_room_id_scoped_to_conversation(&validated.room_id, validated.conversation_id)
    {
        return Err(AppError::Forbidden);
    }
    if rooms.len() >= cfg.max_rooms {
        return Err(AppError::RoomCapacityReached);
    }
    backend
        .allocate_room(SfuRoomSpec {
            room_id: validated.room_id.clone(),
            conversation_id: validated.conversation_id,
            max_participants,
            created_at_unix_secs: now_unix_secs,
        })
        .await
        .map_err(AppError::from)?;
    Ok(())
}

/// Mounts `GET /api/v1/calls/ice-servers` and `POST /api/v1/calls/{call_id}/sfu-token`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    CallsState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new()
        .route("/api/v1/calls/ice-servers", get(get_ice_servers))
        .route("/api/v1/calls/{call_id}/sfu-token", post(issue_sfu_token))
}

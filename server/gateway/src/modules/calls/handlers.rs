//! HTTP handlers and router for `/api/v1/calls/*` (`US-018`, `US-025`, `US-037`, `US-044`, `WP-37`).

use std::sync::Arc;

use axum::extract::{FromRef, Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use tracing::info;

use chat_common::clock::Clock;
use chat_common::config::{
    MAX_SFU_PARTICIPANTS_PER_ROOM, RegionMediaConfig, SfuConfig, TurnServerConfig,
};
use chat_common::error::AppError;
use chat_sfu_node::region::{RegionMediaDirectory, RegionSelection};
use chat_sfu_node::{SfuMediaBackend, SfuRoomSpec};

use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::ClientIp;

use super::active_calls_handler::{ActiveCallsDeps, ActiveCallsQueryPort, get_active_calls};
use super::active_calls_repo::ActiveCallsMetadataRepo;
use super::domain::{build_ice_servers_with_options, build_media_regions_response};
use super::repo::CallMembershipChecker;
use super::sfu_token::{
    CallJoinTokenSigner, SignCallJoinTokenParams, is_room_id_scoped_to_conversation,
    validate_sfu_token_request,
};
use super::types::{
    FallbackSfuEndpoint, IssueSfuTokenRequest, IssueSfuTokenResponse, RegionQuery,
    ValidatedSfuTokenInput,
};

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
    pub region_config: Arc<RegionMediaConfig>,
    pub region_directory: Option<Arc<RegionMediaDirectory>>,
    pub active_calls: Option<ActiveCallsDeps>,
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
            sfu_config: Arc::new(SfuConfig::default()),
            membership_checker: None,
            sfu_backend: None,
            join_token_signer: None,
            region_config: Arc::new(RegionMediaConfig::default()),
            region_directory: None,
            active_calls: None,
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

    /// Attaches Phase 4 Geo-Region routing directory & TURN IP-binding config (`US-044`).
    #[must_use]
    pub fn with_regions(
        mut self,
        region_config: Arc<RegionMediaConfig>,
        region_directory: Option<Arc<RegionMediaDirectory>>,
    ) -> Self {
        self.region_config = region_config;
        self.region_directory = region_directory;
        self
    }

    /// Attaches Wave 5 Track C active call recovery query port & metadata repository (`BLK-W5-01`).
    #[must_use]
    pub fn with_active_calls(
        mut self,
        query_port: Arc<dyn ActiveCallsQueryPort>,
        metadata_repo: Arc<dyn ActiveCallsMetadataRepo>,
    ) -> Self {
        self.active_calls = Some(ActiveCallsDeps {
            query_port,
            metadata_repo,
        });
        self
    }
}

/// `GET /api/v1/calls/regions` — lists configured Geo-SFU / TURN regions (`US-044`).
pub async fn list_media_regions(
    State(state): State<CallsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    let endpoints = state
        .region_directory
        .as_ref()
        .map(|dir| dir.list_regions())
        .unwrap_or_default();
    let default_region = if endpoints.is_empty() && !state.region_config.multi_region_enabled {
        None
    } else {
        Some(state.region_config.local_region.clone())
    };
    Ok((
        StatusCode::OK,
        Json(build_media_regions_response(&endpoints, default_region)),
    ))
}

/// `GET /api/v1/calls/ice-servers[?region=]` (`<= 10/min/user` GCRA, `US-037`, `US-044`, `SEC-G2-L01`).
pub async fn get_ice_servers(
    State(state): State<CallsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Query(query): Query<RegionQuery>,
    client_ip: Option<Extension<ClientIp>>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::IceServersUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let now_unix_secs = state.clock.now_unix_secs();
    let selection = select_region_if_active(&state, query.region.as_deref(), now_unix_secs)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let payload = build_ice_servers_with_options(
        &state.turn_config,
        principal.user_id,
        now_unix_secs,
        client_ip.map(|Extension(ip)| ip.0),
        &state.region_config,
        selection.as_ref(),
    )
    .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((StatusCode::OK, Json(payload)))
}

/// `POST /api/v1/calls/{call_id}/sfu-token[?region=]` (`<= 20/min/user` GCRA, `US-025`, `US-044`).
pub async fn issue_sfu_token(
    State(state): State<CallsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(call_id): Path<String>,
    Query(query): Query<RegionQuery>,
    Json(body): Json<IssueSfuTokenRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::SfuTokenUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let preferred_region = query.region.as_deref().or(body.preferred_region.as_deref());
    let resp = issue_sfu_token_inner(&state, principal, &call_id, &body, preferred_region)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    info!(
        service = "gateway",
        request_id = %req_id.0,
        room_id = %resp.room_id,
        region = ?resp.region,
        failover_applied = resp.failover_applied,
        sframe_required = resp.sframe_required,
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
    preferred_region: Option<&str>,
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

    let membership = checker
        .verify_conversation_member(principal.user_id, validated.conversation_id)
        .await?;

    let now_unix_secs = state.clock.now_unix_secs();
    let selection = select_region_if_active(state, preferred_region, now_unix_secs)?;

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

    Ok(assemble_sfu_token_response(
        &state.sfu_config.signaling_endpoint,
        validated,
        join_token.expose().clone(),
        selection,
        membership.sframe_required,
    ))
}

fn assemble_sfu_token_response(
    default_endpoint: &str,
    validated: ValidatedSfuTokenInput,
    call_join_token: String,
    selection: Option<RegionSelection>,
    sframe_required: bool,
) -> IssueSfuTokenResponse {
    let (sfu_endpoint, region, failover_applied, fallback_sfu_endpoints) = match selection {
        Some(sel) => (
            sel.selected.sfu_signaling_endpoint,
            Some(sel.selected.region_code),
            sel.failover_applied,
            sel.fallback_regions
                .into_iter()
                .map(|r| FallbackSfuEndpoint {
                    region: r.region_code,
                    sfu_endpoint: r.sfu_signaling_endpoint,
                })
                .collect(),
        ),
        None => (default_endpoint.to_owned(), None, false, Vec::new()),
    };
    IssueSfuTokenResponse {
        room_id: validated.room_id,
        sfu_endpoint,
        call_join_token,
        expires_in_secs: validated.ttl_secs,
        can_publish: Some(validated.can_publish),
        can_screen_share: Some(validated.can_screen_share),
        region,
        failover_applied,
        fallback_sfu_endpoints,
        sframe_required,
    }
}

fn select_region_if_active(
    state: &CallsState,
    preferred_region: Option<&str>,
    now_unix_secs: i64,
) -> Result<Option<RegionSelection>, AppError> {
    let Some(dir) = state.region_directory.as_ref() else {
        return Ok(None);
    };
    let has_regions = !dir.list_regions().is_empty();
    if !state.region_config.multi_region_enabled && preferred_region.is_none() {
        return Ok(None);
    }
    if !has_regions && !state.region_config.multi_region_enabled {
        return Ok(None);
    }
    let _timed_out = dir.evaluate_health_timeouts(now_unix_secs);
    dir.select_region(preferred_region, now_unix_secs)
        .map(Some)
        .map_err(AppError::from)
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

/// Mounts `/api/v1/calls/{active,regions,ice-servers,{call_id}/sfu-token}`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    CallsState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new()
        .route("/api/v1/calls/active", get(get_active_calls))
        .route("/api/v1/calls/regions", get(list_media_regions))
        .route("/api/v1/calls/ice-servers", get(get_ice_servers))
        .route("/api/v1/calls/{call_id}/sfu-token", post(issue_sfu_token))
}

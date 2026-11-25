//! Read-only HTTP handler for `GET /api/v1/calls/active` (`api-design.md` §3.2 F, Wave 5 Track C).
//!
//! Enforces JWT-derived `(principal.user_id, principal.device_id)` identity (zero query params),
//! pure read-only RAM lookup (`0` writes to `CallRegistry`, `0` SQL when RAM is empty), and
//! single-batch `conversation_members` verification (`HRK-W5-03`).

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use uuid::Uuid;

use chat_common::error::AppError;

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;
use crate::push::CallPushMediaKind;
use crate::signaling::{ActiveCallsSnapshot, ActiveP2pSnapshot, CandidateSfuRoom};

use super::active_calls_repo::ActiveCallsMetadataRepo;
use super::handlers::CallsState;
use super::types::{ActiveCallsResponse, ActiveP2pCallDto, ActiveSfuRoomDto};

/// Read-only query port bridging `modules::calls` to [`crate::signaling::CallSignalingManager`].
pub trait ActiveCallsQueryPort: Send + Sync + fmt::Debug {
    /// Returns a pure read-only RAM snapshot of active P2P & candidate SFU rooms for `(user_id, device_id)`.
    fn query_active_calls(&self, user_id: Uuid, device_id: Uuid) -> ActiveCallsSnapshot;
}

/// Optional dependencies attached to [`CallsState`] for `GET /api/v1/calls/active`.
#[derive(Debug, Clone)]
pub struct ActiveCallsDeps {
    pub query_port: Arc<dyn ActiveCallsQueryPort>,
    pub metadata_repo: Arc<dyn ActiveCallsMetadataRepo>,
}

/// `GET /api/v1/calls/active` — returns active 1-1 P2P call recovery state (strictly scoped to
/// `(claims.sub, claims.did)`) and rejoinable active SFU group rooms (`Zero-PII`, `0` SDP/ICE).
pub async fn get_active_calls(
    State(state): State<CallsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let server_time_ms = state.clock.now_unix_millis();
    let Some(ref deps) = state.active_calls else {
        return Ok((
            StatusCode::OK,
            Json(ActiveCallsResponse {
                server_time_ms,
                active_p2p_call: None,
                active_sfu_rooms: Vec::new(),
            }),
        ));
    };

    let response = build_active_calls_response(deps, principal, server_time_ms)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;
    Ok((StatusCode::OK, Json(response)))
}

async fn build_active_calls_response(
    deps: &ActiveCallsDeps,
    principal: AuthPrincipal,
    server_time_ms: i64,
) -> Result<ActiveCallsResponse, AppError> {
    let snapshot = deps
        .query_port
        .query_active_calls(principal.user_id, principal.device_id);
    if snapshot.active_p2p_call.is_none() && snapshot.candidate_sfu_rooms.is_empty() {
        return Ok(ActiveCallsResponse {
            server_time_ms,
            active_p2p_call: None,
            active_sfu_rooms: Vec::new(),
        });
    }

    let active_p2p_call = match snapshot.active_p2p_call {
        Some(p2p) => Some(resolve_p2p_dto(deps.metadata_repo.as_ref(), p2p).await?),
        None => None,
    };
    let active_sfu_rooms = resolve_sfu_dtos(
        deps.metadata_repo.as_ref(),
        principal.user_id,
        snapshot.candidate_sfu_rooms,
    )
    .await?;

    Ok(ActiveCallsResponse {
        server_time_ms,
        active_p2p_call,
        active_sfu_rooms,
    })
}

async fn resolve_p2p_dto(
    repo: &dyn ActiveCallsMetadataRepo,
    p2p: ActiveP2pSnapshot,
) -> Result<ActiveP2pCallDto, AppError> {
    let peer_display_name = repo
        .get_peer_display_name(p2p.peer_user_id)
        .await?
        .unwrap_or_else(|| "Caller".to_owned());
    let media_kind = match p2p.media_kind {
        CallPushMediaKind::Audio => "AUDIO",
        CallPushMediaKind::Video => "VIDEO",
    };
    Ok(ActiveP2pCallDto {
        call_id: p2p.call_id,
        conversation_id: p2p.conversation_id,
        peer_user_id: p2p.peer_user_id,
        peer_display_name,
        media_kind: media_kind.to_owned(),
        role: p2p.role.as_str().to_owned(),
        phase: p2p.phase.as_str().to_owned(),
        started_at_ms: p2p.started_at_ms,
        answered_at_ms: p2p.answered_at_ms,
        grace_remaining_secs: p2p.grace_remaining_secs,
    })
}

async fn resolve_sfu_dtos(
    repo: &dyn ActiveCallsMetadataRepo,
    user_id: Uuid,
    candidates: Vec<CandidateSfuRoom>,
) -> Result<Vec<ActiveSfuRoomDto>, AppError> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen = HashSet::with_capacity(candidates.len());
    let unique_conv_ids: Vec<Uuid> = candidates
        .iter()
        .map(|c| c.conversation_id)
        .filter(|id| seen.insert(*id))
        .collect();
    let verified = repo
        .batch_verify_sfu_rooms(user_id, &unique_conv_ids)
        .await?;
    Ok(candidates
        .into_iter()
        .filter_map(|room| {
            let meta = verified.get(&room.conversation_id)?;
            Some(ActiveSfuRoomDto {
                room_id: room.room_id,
                conversation_id: room.conversation_id,
                room_title: meta.room_title.clone(),
                participant_count: u32::try_from(room.participant_count).unwrap_or(u32::MAX),
                sframe_required: meta.sframe_required,
            })
        })
        .collect())
}

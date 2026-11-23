//! Group member HTTP handlers: add members, change role / transfer OWNER & remove/leave (`WP-06`).

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use tracing::info;
use uuid::Uuid;

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;

use super::super::types::{
    AddMembersRequest, RemoveMemberQuery, UpdateMemberRoleRequest, ValidatedAddMembers,
};
use super::{ConversationsState, publish_system_events};

/// `POST /api/v1/conversations/{conversation_id}/members`
pub async fn add_members(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(conversation_id): Path<Uuid>,
    Json(body): Json<AddMembersRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let ValidatedAddMembers(unique_ids) = ValidatedAddMembers::parse(&body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let outcome = state
        .repo
        .add_members(
            principal.user_id,
            conversation_id,
            &unique_ids,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    publish_system_events(state.broker.as_ref(), conversation_id, &outcome.events).await;
    Ok((StatusCode::OK, Json(outcome.detail)))
}

/// `PATCH /api/v1/conversations/{conversation_id}/members/{user_id}`
pub async fn update_member_role(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path((conversation_id, target_user_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<UpdateMemberRoleRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let outcome = state
        .repo
        .update_member_role(
            principal.user_id,
            conversation_id,
            target_user_id,
            body.role,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    publish_system_events(state.broker.as_ref(), conversation_id, &outcome.events).await;
    info!(
        service = "gateway",
        request_id = %req_id.0,
        conversation_id = %conversation_id,
        new_role = body.role.as_db_str(),
        "updated group member role"
    );

    Ok((StatusCode::OK, Json(outcome.detail)))
}

const SFU_KICK_TEARDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(2_500);

fn log_sfu_kick_outcome(
    outcome: Result<Result<usize, chat_common::error::AppError>, tokio::time::error::Elapsed>,
) {
    let err_detail = match outcome {
        Ok(Ok(_)) => return,
        Ok(Err(err)) => err.to_string(),
        Err(_) => "timed out waiting for SFU transport teardown".to_owned(),
    };
    tracing::warn!(
        service = "gateway",
        module = "conversations",
        error = %err_detail,
        "failed to evict removed member from active SFU call"
    );
}

async fn kick_removed_member_from_sfu(
    state: &ConversationsState,
    conversation_id: Uuid,
    target_user_id: Uuid,
) {
    let Some(ref hook) = state.sfu_kick_hook else {
        return;
    };
    let outcome = tokio::time::timeout(
        SFU_KICK_TEARDOWN_TIMEOUT,
        hook.kick_participant_from_conversation(conversation_id, target_user_id),
    )
    .await;
    log_sfu_kick_outcome(outcome);
}

/// `DELETE /api/v1/conversations/{conversation_id}/members/{user_id}?successor_user_id=<uuid>`
pub async fn remove_member(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path((conversation_id, target_user_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<RemoveMemberQuery>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let events = state
        .repo
        .remove_member(
            principal.user_id,
            conversation_id,
            target_user_id,
            query.successor_user_id,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    publish_system_events(state.broker.as_ref(), conversation_id, &events).await;
    kick_removed_member_from_sfu(&state, conversation_id, target_user_id).await;
    Ok(StatusCode::NO_CONTENT)
}

//! Conversation CRUD HTTP handlers: list, create, get detail & update metadata (`WP-06`).

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use uuid::Uuid;

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;

use super::super::types::{
    ConversationDetailDto, ConversationTypeDto, CreateConversationRequest, ListConversationsQuery,
    ListConversationsResponse, UpdateConversationRequest, ValidatedCreateConversation,
    ValidatedUpdateGroup,
};
use super::{ConversationsState, notify_direct_conversation_created, publish_system_events};

/// `GET /api/v1/conversations?cursor=<ts>&limit=50`
pub async fn list_conversations(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Query(query): Query<ListConversationsQuery>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let limit = i64::from(query.limit.unwrap_or(50).clamp(1, 100));
    let (conversations, next_cursor) = state
        .repo
        .list_for_user(principal.user_id, query.cursor, limit)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((
        StatusCode::OK,
        Json(ListConversationsResponse {
            conversations,
            next_cursor,
        }),
    ))
}

/// `POST /api/v1/conversations`
pub async fn create_conversation(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Json(body): Json<CreateConversationRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let cmd = ValidatedCreateConversation::parse(principal.user_id, &body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let now = state.clock.now_utc();

    let (outcome, direct_peer_id) = match cmd {
        ValidatedCreateConversation::Direct { peer_id } => (
            state
                .repo
                .create_direct(principal.user_id, peer_id, now)
                .await
                .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?,
            Some(peer_id),
        ),
        ValidatedCreateConversation::Group { title, others } => (
            state
                .repo
                .create_group(principal.user_id, &title, &others, now)
                .await
                .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?,
            None,
        ),
    };

    if outcome.created
        && let Some(peer_id) = direct_peer_id
    {
        notify_direct_conversation_created(
            state.broker.as_ref(),
            principal.user_id,
            peer_id,
            &outcome.conversation,
        )
        .await;
    }

    publish_system_events(
        state.broker.as_ref(),
        outcome.conversation.id,
        &outcome.events,
    )
    .await;

    let status = if outcome.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(outcome.conversation)))
}

/// `GET /api/v1/conversations/{conversation_id}` — coalesces concurrent hot-room DB reads
/// (`500 -> 1`) via [`chat_sync_engine::coalescer::SingleflightCoalescer`] and enforces
/// per-caller membership in memory (`US-043`, anti-IDOR).
pub async fn get_conversation(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(conversation_id): Path<Uuid>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let key = chat_sync_engine::coalescer::RoomReadKey {
        conversation_id,
        epoch: 0,
        from_seq: 0,
        limit: 0,
    };
    let repo = std::sync::Arc::clone(&state.repo);
    let outcome = state
        .detail_coalescer
        .execute(key, move || async move {
            repo.fetch_detail_unscoped(conversation_id).await
        })
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let Some(detail) = outcome.value else {
        return Err(HttpError::with_request_id(
            chat_common::error::AppError::Forbidden,
            req_id.0,
        ));
    };
    if !detail
        .members
        .iter()
        .any(|member| member.user_id == principal.user_id)
    {
        return Err(HttpError::with_request_id(
            chat_common::error::AppError::Forbidden,
            req_id.0,
        ));
    }

    let detail = enrich_direct_detail_for_viewer(detail, principal.user_id);
    Ok((StatusCode::OK, Json(detail)))
}

fn enrich_direct_detail_for_viewer(
    mut detail: ConversationDetailDto,
    viewer_id: Uuid,
) -> ConversationDetailDto {
    if detail.conv_type == ConversationTypeDto::Direct
        && detail.title.is_none()
        && let Some(peer) = detail.members.iter().find(|m| m.user_id != viewer_id)
    {
        let display = peer.display_name.trim();
        let fallback = if display.is_empty() {
            peer.username.trim()
        } else {
            display
        };
        if !fallback.is_empty() {
            detail.title = Some(fallback.to_owned());
        }
        if detail.avatar_media_id.is_none() {
            detail.avatar_media_id = peer.avatar_media_id;
        }
    }
    detail
}

/// `PATCH /api/v1/conversations/{conversation_id}`
pub async fn update_conversation(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(conversation_id): Path<Uuid>,
    Json(body): Json<UpdateConversationRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let patch = ValidatedUpdateGroup::parse(&body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let outcome = state
        .repo
        .update_group(
            principal.user_id,
            conversation_id,
            patch.title.as_deref(),
            patch.avatar_media_id,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    publish_system_events(state.broker.as_ref(), conversation_id, &outcome.events).await;
    Ok((StatusCode::OK, Json(outcome.detail)))
}

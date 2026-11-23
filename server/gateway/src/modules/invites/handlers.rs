//! HTTP handlers and router for `/api/v1/invites/*` (`US-005`).

use std::sync::Arc;

use axum::extract::{FromRef, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use chrono::Duration;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::{ClientIp, TrustedProxies};

use super::domain::{build_member_added_event, generate_invite_code};
use super::repo::{InvitesRepository, PgInvitesRepository};
use super::types::{
    CreateInviteRequest, CreateInviteResponse, RedeemInviteResponse, ValidatedCreateInvite,
    ValidatedInviteCode,
};

/// Shared state for `/api/v1/invites/*` routes.
#[derive(Debug, Clone)]
pub struct InvitesState {
    pub repo: Arc<dyn InvitesRepository>,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub audit: Arc<AuditLogger>,
    pub clock: Arc<dyn Clock>,
}

impl InvitesState {
    /// Creates production [`InvitesState`] backed by `PostgreSQL`.
    #[must_use]
    pub fn from_pg(
        pool: PgPool,
        rate_limiter: Arc<RateLimitState>,
        broker: Arc<dyn MessageBroker>,
        audit: Arc<AuditLogger>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repo: Arc::new(PgInvitesRepository::new(pool)),
            rate_limiter,
            broker,
            audit,
            clock,
        }
    }
}

/// `POST /api/v1/invites`
pub async fn create_invite(
    State(state): State<InvitesState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<CreateInviteRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let cmd = ValidatedCreateInvite::parse(&body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let code = generate_invite_code();
    let expires_at = state.clock.now_utc() + Duration::hours(i64::from(cmd.expires_in_hours));

    state
        .repo
        .create_invite(
            principal.user_id,
            cmd.invite_type,
            cmd.conversation_id,
            cmd.max_uses,
            &code,
            expires_at,
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::InviteCreated,
            target_type: Some("conversation_invites"),
            target_id: cmd.conversation_id,
            metadata: json!({ "invite_type": cmd.invite_type.as_str() }),
        })
        .await;

    Ok((
        StatusCode::CREATED,
        Json(CreateInviteResponse {
            code,
            invite_type: cmd.invite_type,
            conversation_id: cmd.conversation_id,
            expires_at,
        }),
    ))
}

/// `POST /api/v1/invites/{code}/redeem`
pub async fn redeem_invite(
    State(state): State<InvitesState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Path(code): Path<String>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let valid_code = ValidatedInviteCode::parse(&code)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let outcome = state
        .repo
        .redeem_invite(
            principal.user_id,
            valid_code.as_str(),
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if outcome.newly_joined_group {
        publish_group_join_event(&state, outcome.conversation_id, principal.user_id).await;
    }

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::InviteRedeemed,
            target_type: Some("conversations"),
            target_id: Some(outcome.conversation_id),
            metadata: json!({ "conv_type": outcome.conv_type }),
        })
        .await;

    Ok((
        StatusCode::OK,
        Json(RedeemInviteResponse {
            conversation_id: outcome.conversation_id,
            conv_type: outcome.conv_type,
        }),
    ))
}

/// Mounts `/api/v1/invites` routes.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    InvitesState: FromRef<S>,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
{
    Router::new()
        .route("/api/v1/invites", post(create_invite))
        .route("/api/v1/invites/{code}/redeem", post(redeem_invite))
}

async fn publish_group_join_event(state: &InvitesState, conversation_id: Uuid, user_id: Uuid) {
    let ev = build_member_added_event(conversation_id, user_id);
    publish_invite_event_best_effort(
        state,
        BrokerTopic::Conversation(conversation_id),
        BrokerEvent::ConversationUpdated(ev.clone()),
        "conversation",
    )
    .await;
    publish_invite_event_best_effort(
        state,
        BrokerTopic::User(user_id),
        BrokerEvent::ConversationUpdated(ev),
        "user",
    )
    .await;
}

async fn publish_invite_event_best_effort(
    state: &InvitesState,
    topic: BrokerTopic,
    event: BrokerEvent,
    target: &'static str,
) {
    if let Err(err) = state.broker.publish(topic, event).await {
        tracing::warn!(
            service = "gateway",
            target,
            error_code = err.error_code().as_str(),
            "failed to publish group invite join event"
        );
    }
}

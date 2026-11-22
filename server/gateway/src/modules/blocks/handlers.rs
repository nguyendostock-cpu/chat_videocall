//! HTTP handlers and router for `/api/v1/users/blocks` (`G1-D3`, `WP-06`).

use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::{FromRef, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde_json::json;
use sqlx::PgPool;
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::error::AppError;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::{ClientIp, TrustedProxies};

use super::domain::build_block_sync_event;
use super::repo::{BlocksRepository, PgBlocksRepository, UserBlockChecker};
use super::types::{
    BlockTargetUserId, BlockUserRequest, BlockUserResponse, ListBlockedUsersResponse,
};

/// Shared state for `/api/v1/users/blocks` routes ready for `WP-09` wiring.
#[derive(Debug, Clone)]
pub struct BlocksState {
    pub repo: Arc<dyn BlocksRepository>,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub audit: Arc<AuditLogger>,
    pub clock: Arc<dyn Clock>,
}

impl BlocksState {
    /// Creates production [`BlocksState`] backed by `PostgreSQL`.
    #[must_use]
    pub fn from_pg(
        pool: PgPool,
        rate_limiter: Arc<RateLimitState>,
        broker: Arc<dyn MessageBroker>,
        audit: Arc<AuditLogger>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repo: Arc::new(PgBlocksRepository::new(pool)),
            rate_limiter,
            broker,
            audit,
            clock,
        }
    }

    /// Returns a [`UserBlockChecker`] handle reusable across 1-1 chat and WebSocket pipelines.
    #[must_use]
    pub fn block_checker(&self) -> Arc<dyn UserBlockChecker> {
        Arc::clone(&self.repo) as Arc<dyn UserBlockChecker>
    }
}

#[async_trait]
impl UserBlockChecker for BlocksState {
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError> {
        self.repo.is_blocked_either_way(user_a, user_b).await
    }
}

/// `GET /api/v1/users/blocks`
pub async fn list_blocks(
    State(state): State<BlocksState>,
    principal: AuthPrincipal,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let blocked_users = state
        .repo
        .list_blocks(principal.user_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((
        StatusCode::OK,
        Json(ListBlockedUsersResponse { blocked_users }),
    ))
}

/// `POST /api/v1/users/blocks`
pub async fn block_user(
    State(state): State<BlocksState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<BlockUserRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let target_id = BlockTargetUserId::parse(principal.user_id, body.blocked_user_id, "block")
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .into_inner();

    let now = state.clock.now_utc();
    let blocked_at = state
        .repo
        .block_user(principal.user_id, target_id, now)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    publish_block_sync_event(
        state.broker.as_ref(),
        principal.user_id,
        target_id,
        true,
        now.timestamp_millis(),
    )
    .await;

    record_block_audit(&state, &principal, client_ip, target_id, true).await;
    info!(
        service = "gateway",
        request_id = %req_id.0,
        user_id_hash = %state.audit.user_id_hash(principal.user_id),
        "user block persisted and synced"
    );

    Ok((
        StatusCode::CREATED,
        Json(BlockUserResponse {
            blocked_user_id: target_id,
            blocked_at,
        }),
    ))
}

/// `DELETE /api/v1/users/blocks/{blocked_user_id}`
pub async fn unblock_user(
    State(state): State<BlocksState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Path(blocked_user_id): Path<Uuid>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let target_id = BlockTargetUserId::parse(principal.user_id, blocked_user_id, "unblock")
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .into_inner();

    let now = state.clock.now_utc();
    let _removed = state
        .repo
        .unblock_user(principal.user_id, target_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    publish_block_sync_event(
        state.broker.as_ref(),
        principal.user_id,
        target_id,
        false,
        now.timestamp_millis(),
    )
    .await;

    record_block_audit(&state, &principal, client_ip, target_id, false).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Mounts `/api/v1/users/blocks` and `/api/v1/users/blocks/{blocked_user_id}`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    BlocksState: FromRef<S>,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
{
    Router::new()
        .route("/api/v1/users/blocks", get(list_blocks).post(block_user))
        .route(
            "/api/v1/users/blocks/{blocked_user_id}",
            delete(unblock_user),
        )
}

async fn record_block_audit(
    state: &BlocksState,
    principal: &AuthPrincipal,
    client_ip: std::net::IpAddr,
    target_id: Uuid,
    is_blocked: bool,
) {
    let action = if is_blocked {
        AuditAction::UserBlocked
    } else {
        AuditAction::UserUnblocked
    };
    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action,
            target_type: Some("users"),
            target_id: Some(target_id),
            metadata: json!({ "is_blocked": is_blocked }),
        })
        .await;
}

async fn publish_block_sync_event(
    broker: &dyn MessageBroker,
    blocker_id: Uuid,
    blocked_user_id: Uuid,
    is_blocked: bool,
    updated_at_ms: i64,
) {
    let event = build_block_sync_event(blocked_user_id, is_blocked, updated_at_ms);
    if let Err(err) = broker
        .publish(
            BrokerTopic::User(blocker_id),
            BrokerEvent::UserBlockSynced(event),
        )
        .await
    {
        warn!(
            service = "gateway",
            error_code = err.error_code().as_str(),
            is_blocked,
            "failed to publish UserBlockSynced event"
        );
    }
}

//! HTTP handlers and router for Phase 4 E2EE `PreKey` Bundles & Sender Keys (`US-033`, `WP-37`).

use std::sync::Arc;

use axum::extract::{FromRef, Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, put};
use axum::{Extension, Json, Router};
use serde_json::json;
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_proto::v1 as proto;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::ClientIp;

use super::domain::{
    clamp_sender_key_limit, validate_sender_key_batch, validate_upload_prekey_bundle,
};
use super::repo::E2eeRepository;
use super::types::{
    DistributeSenderKeysRequest, DistributeSenderKeysResponse, FetchPrekeyBundleQuery,
    FetchSenderKeysQuery, UploadPrekeyBundleRequest, UploadPrekeyBundleResponse,
    UserPrekeyBundleResponse,
};

/// Shared state for `/api/v1/e2ee/*` routes.
#[derive(Debug, Clone)]
pub struct E2eeState {
    pub repo: Arc<dyn E2eeRepository>,
    pub broker: Arc<dyn MessageBroker>,
    pub rate_limiter: Arc<RateLimitState>,
    pub audit: Arc<AuditLogger>,
    pub clock: Arc<dyn Clock>,
}

/// `PUT /api/v1/e2ee/keys/prekey-bundle` (`<= 20/min/user`, Ed25519 SPK signature, OPK `<= 200`).
pub async fn upload_prekey_bundle(
    State(state): State<E2eeState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    client_ip: Option<Extension<ClientIp>>,
    Json(body): Json<UploadPrekeyBundleRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::E2eeKeysUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let validated = validate_upload_prekey_bundle(&body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let now = state.clock.now_utc();
    let outcome = state
        .repo
        .upsert_prekey_bundle(principal.user_id, principal.device_id, &validated, now)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if outcome.identity_key_changed {
        state
            .audit
            .log_event(AuditEventInput {
                actor_user_id: Some(principal.user_id),
                actor_device_id: Some(principal.device_id),
                actor_ip: client_ip.map(|Extension(ip)| ip.0),
                action: AuditAction::E2eeIdentityKeyChanged,
                target_type: Some("e2ee_identity_keys"),
                target_id: Some(principal.device_id),
                metadata: json!({
                    "identity_key_version": outcome.identity_key_version,
                    "signed_prekey_id": outcome.signed_prekey_id,
                }),
            })
            .await;
    }

    info!(
        service = "gateway",
        request_id = %req_id.0,
        device_id = %principal.device_id,
        identity_key_version = outcome.identity_key_version,
        available_opks = outcome.available_one_time_prekeys,
        "updated E2EE prekey bundle"
    );

    Ok((
        StatusCode::OK,
        Json(UploadPrekeyBundleResponse {
            device_id: principal.device_id,
            identity_key_version: outcome.identity_key_version,
            signed_prekey_id: outcome.signed_prekey_id,
            available_one_time_prekeys: outcome.available_one_time_prekeys,
            updated_at: outcome.updated_at,
        }),
    ))
}

/// `GET /api/v1/e2ee/users/{user_id}/prekey-bundle[?device_id=]` (`<= 60/min/user`).
pub async fn fetch_user_prekey_bundle(
    State(state): State<E2eeState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(target_user_id): Path<Uuid>,
    Query(query): Query<FetchPrekeyBundleQuery>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::E2eeBundleFetchUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let devices = state
        .repo
        .fetch_user_prekey_bundles(
            principal.user_id,
            target_user_id,
            query.device_id,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((
        StatusCode::OK,
        Json(UserPrekeyBundleResponse {
            user_id: target_user_id,
            devices,
        }),
    ))
}

/// `POST /api/v1/e2ee/conversations/{conversation_id}/sender-keys` (`201 Created`, `<= 30/min/user`).
pub async fn distribute_sender_keys(
    State(state): State<E2eeState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(conversation_id): Path<Uuid>,
    Json(body): Json<DistributeSenderKeysRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::E2eeSenderKeysUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let validated = validate_sender_key_batch(&body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let now = state.clock.now_utc();
    let stored_count = state
        .repo
        .store_sender_key_distributions(
            conversation_id,
            principal.user_id,
            principal.device_id,
            &validated,
            now,
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    publish_sender_key_rotation(state.broker.as_ref(), conversation_id, principal.user_id).await;

    Ok((
        StatusCode::CREATED,
        Json(DistributeSenderKeysResponse {
            conversation_id,
            sender_device_id: principal.device_id,
            key_generation: body.key_generation,
            sframe_epoch: body.sframe_epoch,
            stored_count,
            created_at: now,
        }),
    ))
}

/// `GET /api/v1/e2ee/conversations/{conversation_id}/sender-keys[?since_id=&limit=]` (`<= 60/min/user`).
pub async fn fetch_pending_sender_keys(
    State(state): State<E2eeState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(conversation_id): Path<Uuid>,
    Query(query): Query<FetchSenderKeysQuery>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::E2eeBundleFetchUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let since_id = i64::try_from(query.since_id.unwrap_or(0)).unwrap_or(i64::MAX);
    let limit = clamp_sender_key_limit(query.limit);
    let resp = state
        .repo
        .fetch_pending_sender_keys(
            conversation_id,
            principal.user_id,
            principal.device_id,
            since_id,
            limit,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((StatusCode::OK, Json(resp)))
}

async fn publish_sender_key_rotation(
    broker: &dyn MessageBroker,
    conversation_id: Uuid,
    actor_user_id: Uuid,
) {
    let event = BrokerEvent::ConversationUpdated(proto::ConversationEvent {
        conversation_id: conversation_id.to_string(),
        event_kind: "E2EE_SENDER_KEY_ROTATED".to_owned(),
        actor_user_id: actor_user_id.to_string(),
        target_user_id: String::new(),
        new_role: 0,
        new_title: String::new(),
        timeline_epoch: 0,
        seq_id: 0,
    });
    if let Err(err) = broker
        .publish(BrokerTopic::Conversation(conversation_id), event)
        .await
    {
        warn!(
            service = "gateway",
            conversation_id = %conversation_id,
            error_code = err.error_code().as_str(),
            "failed to broadcast E2EE sender-key rotation notice"
        );
    }
}

/// Mounts all `/api/v1/e2ee/*` REST routes into the gateway `v1_router`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    E2eeState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new()
        .route("/api/v1/e2ee/keys/prekey-bundle", put(upload_prekey_bundle))
        .route(
            "/api/v1/e2ee/users/{user_id}/prekey-bundle",
            get(fetch_user_prekey_bundle),
        )
        .route(
            "/api/v1/e2ee/conversations/{conversation_id}/sender-keys",
            get(fetch_pending_sender_keys).post(distribute_sender_keys),
        )
}

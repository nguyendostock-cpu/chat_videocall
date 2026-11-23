//! HTTP handlers and router for `/api/v1/devices/*` (`US-002`, `US-021`, `US-022`).

use std::sync::Arc;

use axum::extract::{FromRef, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker, SessionRevokedSignal};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::{ClientIp, TrustedProxies};

use super::domain::map_device_dtos;
use super::repo::{DevicesRepository, PgDevicesRepository};
use super::types::{ListDevicesResponse, UpdatePushTokenRequest, ValidatedPushTokenUpdate};

/// Shared state for `/api/v1/devices/*` routes.
#[derive(Debug, Clone)]
pub struct DevicesState {
    pub repo: Arc<dyn DevicesRepository>,
    pub jwt: AuthJwtState,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub audit: Arc<AuditLogger>,
}

impl DevicesState {
    /// Creates production [`DevicesState`] backed by `PostgreSQL`.
    #[must_use]
    pub fn from_pg(
        pool: PgPool,
        jwt: AuthJwtState,
        rate_limiter: Arc<RateLimitState>,
        broker: Arc<dyn MessageBroker>,
        audit: Arc<AuditLogger>,
    ) -> Self {
        Self {
            repo: Arc::new(PgDevicesRepository::new(pool)),
            jwt,
            rate_limiter,
            broker,
            audit,
        }
    }
}

/// `GET /api/v1/devices`
pub async fn list_devices(
    State(state): State<DevicesState>,
    principal: AuthPrincipal,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let rows = state
        .repo
        .list_active_devices(principal.user_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    let devices = map_device_dtos(rows, principal.device_id);
    Ok((StatusCode::OK, Json(ListDevicesResponse { devices })))
}

/// `PUT /api/v1/devices/current/push-token`
pub async fn update_push_token(
    State(state): State<DevicesState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Json(body): Json<UpdatePushTokenRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let tokens = ValidatedPushTokenUpdate::parse(body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let updated = state
        .repo
        .update_push_tokens(
            principal.user_id,
            principal.device_id,
            tokens.push_token.as_ref().map(|t| t.expose().as_str()),
            tokens.voip_token.as_ref().map(|t| t.expose().as_str()),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if !updated {
        return Err(HttpError::with_request_id(AppError::NotFound, req_id.0));
    }

    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/devices/{device_id}`
pub async fn revoke_device(
    State(state): State<DevicesState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Path(target_device_id): Path<Uuid>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let revoked_sver = state
        .repo
        .revoke_device(principal.user_id, target_device_id, "USER_REVOKED")
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let Some(old_sver) = revoked_sver else {
        return Err(HttpError::with_request_id(AppError::NotFound, req_id.0));
    };

    state.jwt.mark_revoked(target_device_id, old_sver);
    if let Err(err) = state
        .broker
        .publish(
            BrokerTopic::SessionRevocations,
            BrokerEvent::SessionRevoked(SessionRevokedSignal {
                user_id: principal.user_id,
                device_id: target_device_id,
                revoked_session_ver: old_sver,
                reason: "USER_REVOKED".to_owned(),
            }),
        )
        .await
    {
        tracing::warn!(
            service = "gateway",
            device_id = %target_device_id,
            error_code = err.error_code().as_str(),
            "failed to publish device revocation event"
        );
    }

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::DeviceRevoked,
            target_type: Some("user_devices"),
            target_id: Some(target_device_id),
            metadata: json!({
                "revoked_session_ver": old_sver,
                "self_revoke": target_device_id == principal.device_id,
            }),
        })
        .await;

    Ok(StatusCode::NO_CONTENT)
}

/// Mounts `/api/v1/devices` routes.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    DevicesState: FromRef<S>,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
{
    Router::new()
        .route("/api/v1/devices", get(list_devices))
        .route("/api/v1/devices/current/push-token", put(update_push_token))
        .route("/api/v1/devices/{device_id}", delete(revoke_device))
}

//! Refresh rotation, token reuse detection & logout HTTP handlers (`WP-02`, `ADR-004`).

use std::net::IpAddr;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Duration as ChronoDuration;
use serde_json::json;
use tracing::warn;
use uuid::Uuid;

use chat_common::error::{AppError, ErrorCode};
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Redacted};

use crate::audit::{AuditAction, AuditEventInput};
use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;
use crate::middleware::real_ip::ClientIp;

use super::super::crypto::{generate_csprng_token, hash_token_sha256};
use super::super::types::{
    REFRESH_TOKEN_TTL_DAYS, RefreshRequest, RefreshResponse, RefreshTokenOutcome,
    RevokedDeviceVersion,
};
use super::{
    AuthState, issue_session_access_token, publish_revocations_and_mark_cache, unauthenticated_err,
};

/// `POST /api/v1/auth/refresh`
pub async fn refresh(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<RefreshRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthRefreshIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let incoming = Redacted::new(body.refresh_token);
    if incoming.expose().is_empty() {
        return Err(unauthenticated_err(&req_id));
    }

    let incoming_hash = hash_token_sha256(incoming.expose());
    drop(incoming);

    let now = state.clock.now_utc();
    let (new_refresh_token, new_hash) = generate_csprng_token();
    let new_expires_at = now + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS);

    let outcome = state
        .repo
        .rotate_refresh_token(
            body.device_id,
            &incoming_hash,
            &new_hash,
            new_expires_at,
            now,
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    handle_refresh_outcome(
        &state,
        body.device_id,
        client_ip,
        &req_id,
        outcome,
        new_refresh_token,
    )
    .await
}

/// `POST /api/v1/auth/logout`
pub async fn logout(
    State(state): State<AuthState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    let old_sver = state
        .repo
        .logout_device(
            principal.user_id,
            principal.device_id,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    let revoked = [RevokedDeviceVersion {
        device_id: principal.device_id,
        session_ver: old_sver.unwrap_or(principal.session_ver),
    }];
    publish_revocations_and_mark_cache(&state, principal.user_id, &revoked, "USER_REVOKED").await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::UserLoggedOut,
            target_type: Some("user_devices"),
            target_id: Some(principal.device_id),
            metadata: json!({}),
        })
        .await;

    Ok(StatusCode::NO_CONTENT)
}

async fn handle_refresh_outcome(
    state: &AuthState,
    device_id: Uuid,
    client_ip: IpAddr,
    req_id: &RequestId,
    outcome: RefreshTokenOutcome,
    new_refresh_token: Redacted<String>,
) -> Result<(StatusCode, Json<RefreshResponse>), HttpError> {
    match outcome {
        RefreshTokenOutcome::Rotated {
            user_id,
            session_ver,
        } => {
            let access_token =
                issue_session_access_token(state, user_id, device_id, session_ver, req_id)?;
            Ok((
                StatusCode::OK,
                Json(RefreshResponse {
                    access_token: access_token.expose().clone(),
                    access_expires_in_secs: ACCESS_TOKEN_TTL_SECS,
                    refresh_token: new_refresh_token.expose().clone(),
                }),
            ))
        }
        RefreshTokenOutcome::ReusedCompromised {
            user_id,
            revoked_session_ver,
        } => Err(handle_refresh_reuse(
            state,
            user_id,
            device_id,
            revoked_session_ver,
            client_ip,
            req_id,
        )
        .await),
        RefreshTokenOutcome::AlreadyRevoked => Err(HttpError::with_request_id(
            AppError::Auth {
                code: ErrorCode::SessionRevoked,
            },
            req_id.0.clone(),
        )),
        RefreshTokenOutcome::ExpiredOrMissing => Err(unauthenticated_err(req_id)),
    }
}

async fn handle_refresh_reuse(
    state: &AuthState,
    user_id: Uuid,
    device_id: Uuid,
    revoked_session_ver: u32,
    client_ip: IpAddr,
    req_id: &RequestId,
) -> HttpError {
    warn!(
        service = "gateway",
        user_id_hash = %state.audit.user_id_hash(user_id),
        device_id = %device_id,
        "refresh token reuse detected; revoking compromised device session"
    );
    let compromised = [RevokedDeviceVersion {
        device_id,
        session_ver: revoked_session_ver,
    }];
    publish_revocations_and_mark_cache(state, user_id, &compromised, "TOKEN_REUSE").await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(user_id),
            actor_device_id: Some(device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::TokenReuseDetected,
            target_type: Some("user_devices"),
            target_id: Some(device_id),
            metadata: json!({ "revoked_session_ver": revoked_session_ver }),
        })
        .await;

    HttpError::with_request_id(
        AppError::Auth {
            code: ErrorCode::SessionCompromised,
        },
        req_id.0.clone(),
    )
}

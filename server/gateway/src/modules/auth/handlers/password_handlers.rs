//! Password change, forgot-password & reset-password HTTP handlers (`US-003`, `WP-02`).

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::Duration as ChronoDuration;
use serde_json::json;
use tracing::warn;

use chat_common::error::{AppError, ErrorCode};
use chat_common::security::Redacted;

use crate::audit::{AuditAction, AuditEventInput};
use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;
use crate::middleware::real_ip::ClientIp;

use super::super::crypto::{generate_csprng_token, hash_token_sha256};
use super::super::domain::{validate_email, validate_password};
use super::super::types::{
    ChangePasswordRequest, ForgotPasswordRequest, ForgotPasswordResponse, RESET_TOKEN_TTL_MINUTES,
    ResetPasswordRequest,
};
use super::{AuthState, publish_revocations_and_mark_cache};

/// `POST /api/v1/auth/password/change`
pub async fn change_password(
    State(state): State<AuthState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::PasswordChangeUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let current_pw = Redacted::new(body.current_password);
    let new_pw = Redacted::new(body.new_password);
    let new_hash =
        verify_and_hash_new_password(&state, principal.user_id, current_pw, new_pw, &req_id)
            .await?;

    let revoked_others = state
        .repo
        .change_password_and_revoke_others(
            principal.user_id,
            principal.device_id,
            &new_hash,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    publish_revocations_and_mark_cache(
        &state,
        principal.user_id,
        &revoked_others,
        "PASSWORD_CHANGED",
    )
    .await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::PasswordChanged,
            target_type: Some("users"),
            target_id: Some(principal.user_id),
            metadata: json!({ "revoked_other_devices": revoked_others.len() }),
        })
        .await;

    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/auth/password/forgot`
pub async fn forgot_password(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<ForgotPasswordRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthStrictIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let email = Redacted::new(body.email.trim().to_owned());
    if validate_email(email.expose()).is_ok() {
        dispatch_reset_token_if_active(&state, email, client_ip, &req_id).await;
    }

    Ok((
        StatusCode::ACCEPTED,
        Json(ForgotPasswordResponse {
            message: "If an account with that email exists, password reset instructions have been sent.",
        }),
    ))
}

/// `POST /api/v1/auth/password/reset`
pub async fn reset_password(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<ResetPasswordRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthStrictIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let reset_token = Redacted::new(body.reset_token.trim().to_owned());
    let new_pw = Redacted::new(body.new_password);
    if reset_token.expose().is_empty() {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "reset_token is required".to_owned(),
            },
            req_id.0,
        ));
    }
    validate_password(new_pw.expose())
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let token_hash = hash_token_sha256(reset_token.expose());
    drop(reset_token);

    let new_hash = state
        .hash_password(new_pw)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let outcome = state
        .repo
        .reset_password_with_token(&token_hash, &new_hash, state.clock.now_utc())
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let Some((user_id, revoked_all)) = outcome else {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "Invalid or expired reset token".to_owned(),
            },
            req_id.0,
        ));
    };

    publish_revocations_and_mark_cache(&state, user_id, &revoked_all, "PASSWORD_RESET").await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(user_id),
            actor_device_id: None,
            actor_ip: Some(client_ip),
            action: AuditAction::PasswordResetCompleted,
            target_type: Some("users"),
            target_id: Some(user_id),
            metadata: json!({ "revoked_all_devices": revoked_all.len() }),
        })
        .await;

    Ok(StatusCode::NO_CONTENT)
}

async fn verify_and_hash_new_password(
    state: &AuthState,
    user_id: uuid::Uuid,
    current_pw: Redacted<String>,
    new_pw: Redacted<String>,
    req_id: &RequestId,
) -> Result<String, HttpError> {
    validate_password(new_pw.expose())
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let existing_hash = state
        .repo
        .get_password_hash(user_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0.clone()))?;
    let ok = state
        .verify_password(current_pw, existing_hash)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    if !ok {
        return Err(HttpError::with_request_id(
            AppError::Auth {
                code: ErrorCode::Unauthenticated,
            },
            req_id.0.clone(),
        ));
    }
    state
        .hash_password(new_pw)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))
}

async fn dispatch_reset_token_if_active(
    state: &AuthState,
    email: Redacted<String>,
    client_ip: std::net::IpAddr,
    req_id: &RequestId,
) {
    let (raw_token, token_hash) = generate_csprng_token();
    let expires_at = state.clock.now_utc() + ChronoDuration::minutes(RESET_TOKEN_TTL_MINUTES);

    let Ok(Some(user_id)) = state
        .repo
        .create_email_reset_token(email.expose(), &token_hash, expires_at)
        .await
    else {
        return;
    };

    if let Err(err) = state
        .reset_notifier
        .send_reset_token(user_id, email, raw_token)
        .await
    {
        warn!(
            service = "gateway",
            request_id = %req_id.0,
            error_code = err.error_code().as_str(),
            "failed to dispatch password reset email notification"
        );
    }

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(user_id),
            actor_device_id: None,
            actor_ip: Some(client_ip),
            action: AuditAction::PasswordResetRequested,
            target_type: Some("users"),
            target_id: Some(user_id),
            metadata: json!({ "issued_via": "EMAIL" }),
        })
        .await;
}

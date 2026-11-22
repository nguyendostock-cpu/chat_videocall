//! Auth config, signup & login HTTP handlers (`WP-02`).

use std::net::IpAddr;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde_json::json;
use uuid::Uuid;

use chat_common::config::{MAX_ATTACHMENT_BYTES, MAX_TEXT_BYTES};
use chat_common::error::AppError;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Redacted};

use crate::audit::{AuditAction, AuditEventInput};
use crate::middleware::auth_jwt::{HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;
use crate::middleware::real_ip::ClientIp;

use super::super::crypto::generate_csprng_token;
use super::super::domain::lockout_wait_secs;
use super::super::types::{
    AuthConfigResponse, AuthSessionResponse, AuthUserDto, LoginRequest, LoginSessionParams,
    LoginUserRecord, REFRESH_TOKEN_TTL_DAYS, RegisterParams, RegisterRequest, RevokedDeviceVersion,
    ValidatedLoginInput, ValidatedRegisterInput,
};
use super::{
    AuthState, issue_session_access_token, publish_revocations_and_mark_cache, unauthenticated_err,
};

/// `GET /api/v1/auth/config`
pub async fn get_auth_config(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthConfigIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    let cfg = state.config_store.load();
    Ok((
        StatusCode::OK,
        Json(AuthConfigResponse {
            allow_public_signup: cfg.allow_public_signup,
            max_attachment_bytes: MAX_ATTACHMENT_BYTES,
            max_text_bytes: MAX_TEXT_BYTES,
        }),
    ))
}

/// `POST /api/v1/auth/register`
pub async fn register(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<RegisterRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthStrictIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let allow_public = state.config_store.load().allow_public_signup;
    let input = ValidatedRegisterInput::parse(body, allow_public)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let password_hash = state
        .hash_password(input.password)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let now = state.clock.now_utc();
    let (user_id, device_id) = (Uuid::now_v7(), Uuid::now_v7());
    let (refresh_token, refresh_hash) = generate_csprng_token();
    let platform = input.platform.clone();

    let user = state
        .repo
        .register_user(RegisterParams {
            user_id,
            device_id,
            username: input.username,
            email: input.email,
            password_hash,
            display_name: input.display_name,
            device_name: input.device_name,
            platform: input.platform,
            app_version: input.app_version,
            refresh_token_hash: refresh_hash,
            refresh_expires_at: now + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS),
            invite_code: input.invite_code,
            require_valid_invite: !allow_public,
            now,
        })
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let access_token = issue_session_access_token(&state, user.id, device_id, 1, &req_id)?;
    record_session_audit(
        &state,
        user.id,
        device_id,
        client_ip,
        AuditAction::UserRegistered,
        "users",
        user.id,
        &platform,
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(AuthSessionResponse {
            user,
            device_id,
            access_token: access_token.expose().clone(),
            access_expires_in_secs: ACCESS_TOKEN_TTL_SECS,
            refresh_token: refresh_token.expose().clone(),
        }),
    ))
}

/// `POST /api/v1/auth/login`
pub async fn login(
    State(state): State<AuthState>,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<LoginRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_ip(RateLimitBucket::AuthStrictIp, client_ip)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let input = ValidatedLoginInput::parse(body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let now = state.clock.now_utc();
    let ValidatedLoginInput {
        identifier,
        password,
        device_id,
        device_name,
        platform,
        app_version,
    } = input;
    let user_rec =
        verify_login_user_and_password(&state, &identifier, password, client_ip, &req_id, now)
            .await?;

    let response = complete_login_and_issue_tokens(
        &state,
        user_rec,
        LoginDeviceMeta {
            device_id,
            device_name,
            platform,
            app_version,
        },
        client_ip,
        &req_id,
        now,
    )
    .await?;
    Ok((StatusCode::OK, Json(response)))
}

struct LoginDeviceMeta {
    device_id: Option<Uuid>,
    device_name: String,
    platform: String,
    app_version: String,
}

async fn complete_login_and_issue_tokens(
    state: &AuthState,
    user_rec: LoginUserRecord,
    meta: LoginDeviceMeta,
    client_ip: IpAddr,
    req_id: &RequestId,
    now: DateTime<Utc>,
) -> Result<AuthSessionResponse, HttpError> {
    let (refresh_token, refresh_hash) = generate_csprng_token();
    let platform = meta.platform.clone();
    let session = state
        .repo
        .complete_login_session(LoginSessionParams {
            user_id: user_rec.id,
            requested_device_id: meta.device_id,
            device_name: meta.device_name,
            platform: meta.platform,
            app_version: meta.app_version,
            refresh_token_hash: refresh_hash,
            refresh_expires_at: now + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS),
            now,
        })
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if let Some(old_sver) = session.superseded_session_ver {
        let superseded = [RevokedDeviceVersion {
            device_id: session.device_id,
            session_ver: old_sver,
        }];
        publish_revocations_and_mark_cache(state, user_rec.id, &superseded, "USER_REVOKED").await;
    }

    let access_token = issue_session_access_token(
        state,
        user_rec.id,
        session.device_id,
        session.session_ver,
        req_id,
    )?;
    record_session_audit(
        state,
        user_rec.id,
        session.device_id,
        client_ip,
        AuditAction::UserLoggedIn,
        "user_devices",
        session.device_id,
        &platform,
    )
    .await;

    Ok(AuthSessionResponse {
        user: AuthUserDto {
            id: user_rec.id,
            username: user_rec.username,
            email: user_rec.email,
            display_name: user_rec.display_name,
            avatar_media_id: user_rec.avatar_media_id,
            created_at: user_rec.created_at,
        },
        device_id: session.device_id,
        access_token: access_token.expose().clone(),
        access_expires_in_secs: ACCESS_TOKEN_TTL_SECS,
        refresh_token: refresh_token.expose().clone(),
    })
}

async fn verify_login_user_and_password(
    state: &AuthState,
    identifier: &str,
    password: Redacted<String>,
    client_ip: IpAddr,
    req_id: &RequestId,
    now: DateTime<Utc>,
) -> Result<LoginUserRecord, HttpError> {
    let user_opt = state
        .repo
        .find_user_for_login(identifier)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let Some(user_rec) = user_opt else {
        state
            .dummy_verify_timing_safe(password)
            .await
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
        state
            .audit
            .log_auth_failure(&req_id.0, AuditAction::UserLoginFailed, "UNAUTHENTICATED");
        return Err(unauthenticated_err(req_id));
    };

    if user_rec.status != "ACTIVE" {
        return Err(HttpError::with_request_id(
            AppError::Forbidden,
            req_id.0.clone(),
        ));
    }

    if let Some(locked_until) = user_rec.locked_until
        && locked_until > now
    {
        return Err(HttpError::with_request_id(
            AppError::RateLimited {
                retry_after_secs: lockout_wait_secs(locked_until, now),
            },
            req_id.0.clone(),
        ));
    }

    let password_valid = state
        .verify_password(password, user_rec.password_hash.clone())
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if !password_valid {
        return Err(handle_wrong_password(state, user_rec.id, client_ip, req_id, now).await);
    }
    Ok(user_rec)
}

async fn handle_wrong_password(
    state: &AuthState,
    user_id: Uuid,
    client_ip: IpAddr,
    req_id: &RequestId,
    now: DateTime<Utc>,
) -> HttpError {
    let (attempts, locked_until) = match state.repo.record_failed_login(user_id, now).await {
        Ok(res) => res,
        Err(err) => return HttpError::with_request_id(err, req_id.0.clone()),
    };

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(user_id),
            actor_device_id: None,
            actor_ip: Some(client_ip),
            action: AuditAction::UserLoginFailed,
            target_type: Some("users"),
            target_id: Some(user_id),
            metadata: json!({ "failed_attempts": attempts, "locked": locked_until.is_some() }),
        })
        .await;

    if let Some(until) = locked_until {
        return HttpError::with_request_id(
            AppError::RateLimited {
                retry_after_secs: lockout_wait_secs(until, now),
            },
            req_id.0.clone(),
        );
    }
    unauthenticated_err(req_id)
}

#[allow(clippy::too_many_arguments)]
async fn record_session_audit(
    state: &AuthState,
    user_id: Uuid,
    device_id: Uuid,
    client_ip: IpAddr,
    action: AuditAction,
    target_type: &'static str,
    target_id: Uuid,
    platform: &str,
) {
    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(user_id),
            actor_device_id: Some(device_id),
            actor_ip: Some(client_ip),
            action,
            target_type: Some(target_type),
            target_id: Some(target_id),
            metadata: json!({ "platform": platform }),
        })
        .await;
}

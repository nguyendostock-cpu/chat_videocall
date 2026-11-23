//! HTTP handlers and router for `/api/v1/users/me` & `/api/v1/users/search` (`US-005`, `US-006`).

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{FromRef, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use sqlx::PgPool;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::error::{AppError, ErrorCode};
use chat_common::security::Redacted;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker, SessionRevokedSignal};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::{ClientIp, TrustedProxies};

use super::domain::{
    build_anonymized_identity, build_like_search_pattern, verify_argon2_password_sync,
};
use super::repo::{PgUsersRepository, UsersRepository};
use super::types::{
    DeleteAccountOutcome, DeleteAccountParams, DeleteAccountRequest, RevokedUserDevice,
    SearchUsersQuery, SearchUsersResponse, UpdateProfileRequest, ValidatedDeleteAccountInput,
    ValidatedProfileUpdate, ValidatedSearchQuery,
};

/// Optional dependencies wired in `WP-19a` for `DELETE /api/v1/users/me` (`US-006` AC#3).
#[derive(Debug, Clone)]
pub struct AccountDeletionDeps {
    pub argon2_semaphore: Arc<Semaphore>,
    pub argon2_acquire_timeout: Duration,
    pub jwt: AuthJwtState,
    pub broker: Arc<dyn MessageBroker>,
    pub audit: Arc<AuditLogger>,
    pub clock: Arc<dyn Clock>,
}

impl AccountDeletionDeps {
    /// Constructs [`AccountDeletionDeps`] with explicit semaphore, timeout, revocation cache,
    /// message broker, audit logger, and clock.
    #[must_use]
    pub fn new(
        argon2_semaphore: Arc<Semaphore>,
        argon2_acquire_timeout: Duration,
        jwt: AuthJwtState,
        broker: Arc<dyn MessageBroker>,
        audit: Arc<AuditLogger>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            argon2_semaphore,
            argon2_acquire_timeout,
            jwt,
            broker,
            audit,
            clock,
        }
    }
}

/// Shared state for `/api/v1/users/*` routes owned by `WP-02` & extended in `WP-14`.
#[derive(Debug, Clone)]
pub struct UsersState {
    pub repo: Arc<dyn UsersRepository>,
    pub rate_limiter: Arc<RateLimitState>,
    pub account_deletion: Option<AccountDeletionDeps>,
}

impl UsersState {
    /// Creates [`UsersState`] from an explicit [`UsersRepository`].
    #[must_use]
    pub fn new(repo: Arc<dyn UsersRepository>, rate_limiter: Arc<RateLimitState>) -> Self {
        Self {
            repo,
            rate_limiter,
            account_deletion: None,
        }
    }

    /// Creates production [`UsersState`] backed by `PostgreSQL` (Wave 1 signature preserved).
    #[must_use]
    pub fn from_pg(pool: PgPool, rate_limiter: Arc<RateLimitState>) -> Self {
        Self::new(Arc::new(PgUsersRepository::new(pool)), rate_limiter)
    }

    /// Attaches dependencies required for `DELETE /api/v1/users/me` (`WP-19a` wiring).
    #[must_use]
    pub fn with_account_deletion(mut self, deps: AccountDeletionDeps) -> Self {
        self.account_deletion = Some(deps);
        self
    }
}

/// `GET /api/v1/users/me`
pub async fn get_me(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let profile = state
        .repo
        .get_me(principal.user_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0))?;

    Ok((StatusCode::OK, Json(profile)))
}

/// `PATCH /api/v1/users/me`
pub async fn update_me(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Json(body): Json<UpdateProfileRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let patch = ValidatedProfileUpdate::parse(body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let updated = state
        .repo
        .update_me(
            principal.user_id,
            patch.display_name.as_deref(),
            patch.avatar_media_id,
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0))?;

    Ok((StatusCode::OK, Json(updated)))
}

/// `DELETE /api/v1/users/me` (`US-006` AC#3 — Apple 5.1.1(v) & Google Play Account Deletion).
pub async fn delete_my_account(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<DeleteAccountRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let deps = state.account_deletion.as_ref().ok_or_else(|| {
        HttpError::with_request_id(
            AppError::ExternalUnavailable {
                service: "account_deletion",
            },
            req_id.0.clone(),
        )
    })?;

    let input = ValidatedDeleteAccountInput::parse(body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    verify_caller_password(
        &state,
        deps,
        principal.user_id,
        input.current_password,
        &req_id,
    )
    .await?;

    let (anonymized_username, anonymized_email) = build_anonymized_identity(principal.user_id);
    let outcome = state
        .repo
        .delete_account_and_revoke(DeleteAccountParams {
            user_id: principal.user_id,
            anonymized_username,
            anonymized_email,
            now: deps.clock.now_utc(),
        })
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0.clone()))?;

    finalize_account_deletion(deps, &principal, client_ip, &req_id, &outcome).await;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/users/search?username=<q>&limit=20`
pub async fn search_users(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Query(query): Query<SearchUsersQuery>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::UserSearchUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let validated = ValidatedSearchQuery::parse(&query)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let pattern = build_like_search_pattern(&validated.username);

    let users = state
        .repo
        .search_users(principal.user_id, &pattern, validated.limit)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((StatusCode::OK, Json(SearchUsersResponse { users })))
}

/// Mounts `/api/v1/users/me` (`GET`/`PATCH`/`DELETE`) and `/api/v1/users/search`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    UsersState: FromRef<S>,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
{
    Router::new()
        .route(
            "/api/v1/users/me",
            get(get_me).patch(update_me).delete(delete_my_account),
        )
        .route("/api/v1/users/search", get(search_users))
}

async fn verify_caller_password(
    state: &UsersState,
    deps: &AccountDeletionDeps,
    user_id: uuid::Uuid,
    password: Redacted<String>,
    req_id: &RequestId,
) -> Result<(), HttpError> {
    let phc_hash = state
        .repo
        .get_password_hash(user_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0.clone()))?;

    let permit = acquire_argon2_permit(&deps.argon2_semaphore, deps.argon2_acquire_timeout)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let verified = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        verify_argon2_password_sync(password.expose(), &phc_hash)
    })
    .await
    .map_err(|err| HttpError::with_request_id(AppError::Internal(Box::new(err)), req_id.0.clone()))?
    .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if !verified {
        return Err(HttpError::with_request_id(
            AppError::Auth {
                code: ErrorCode::Unauthenticated,
            },
            req_id.0.clone(),
        ));
    }
    Ok(())
}

async fn acquire_argon2_permit(
    semaphore: &Arc<Semaphore>,
    acquire_timeout: Duration,
) -> Result<OwnedSemaphorePermit, AppError> {
    let sem = Arc::clone(semaphore);
    if acquire_timeout.is_zero() {
        sem.try_acquire_owned()
            .map_err(|_| AppError::ExternalUnavailable {
                service: "argon2_semaphore",
            })
    } else {
        tokio::time::timeout(acquire_timeout, sem.acquire_owned())
            .await
            .map_err(|_| AppError::ExternalUnavailable {
                service: "argon2_semaphore",
            })?
            .map_err(|_| AppError::ExternalUnavailable {
                service: "argon2_semaphore",
            })
    }
}

async fn finalize_account_deletion(
    deps: &AccountDeletionDeps,
    principal: &AuthPrincipal,
    client_ip: std::net::IpAddr,
    req_id: &RequestId,
    outcome: &DeleteAccountOutcome,
) {
    deps.jwt
        .mark_revoked(principal.device_id, principal.session_ver);
    for dev in &outcome.revoked_devices {
        deps.jwt
            .mark_revoked(dev.device_id, dev.revoked_session_ver);
        publish_account_deleted_revocation(deps, principal.user_id, dev).await;
    }

    deps.audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::AccountDeleted,
            target_type: Some("users"),
            target_id: Some(principal.user_id),
            metadata: json!({
                "revoked_devices": outcome.revoked_devices.len(),
                "transferred_groups": outcome.transferred_group_count,
            }),
        })
        .await;

    info!(
        service = "gateway",
        request_id = %req_id.0,
        user_id_hash = %deps.audit.user_id_hash(principal.user_id),
        revoked_devices = outcome.revoked_devices.len(),
        "user account deleted and PII anonymized"
    );
}

async fn publish_account_deleted_revocation(
    deps: &AccountDeletionDeps,
    user_id: Uuid,
    dev: &RevokedUserDevice,
) {
    let signal = BrokerEvent::SessionRevoked(SessionRevokedSignal {
        user_id,
        device_id: dev.device_id,
        revoked_session_ver: dev.revoked_session_ver,
        reason: "ACCOUNT_DELETED".to_owned(),
    });
    if let Err(err) = deps
        .broker
        .publish(BrokerTopic::SessionRevocations, signal)
        .await
    {
        warn!(
            service = "gateway",
            device_id = %dev.device_id,
            error_code = err.error_code().as_str(),
            "best-effort broker publish of account-deleted revocation failed"
        );
    }
}

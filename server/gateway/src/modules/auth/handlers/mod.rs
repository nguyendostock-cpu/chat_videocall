//! Shared state, revocation fanout and router wiring for `/api/v1/auth/*` (`WP-02`).

mod password_handlers;
mod refresh_handlers;
mod session_handlers;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::FromRef;
use axum::routing::{get, post};
use sqlx::PgPool;
use tokio::sync::Semaphore;
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::config::RuntimeConfigStore;
use chat_common::error::{AppError, ErrorCode};
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Redacted};
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker, SessionRevokedSignal};

use crate::audit::AuditLogger;
use crate::middleware::auth_jwt::{AuthJwtState, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitState;
use crate::middleware::real_ip::TrustedProxies;

use super::crypto::{dummy_verify_timing_safe, hash_password_blocking, verify_password_blocking};
use super::repo::{
    AuthRepository, NoopPasswordResetNotifier, PasswordResetNotifier, PgAuthRepository,
};
use super::types::RevokedDeviceVersion;

pub use password_handlers::{change_password, forgot_password, reset_password};
pub use refresh_handlers::{logout, refresh};
pub use session_handlers::{get_auth_config, login, register};

/// Shared state for `/api/v1/auth/*` routes.
#[derive(Debug, Clone)]
pub struct AuthState {
    pub repo: Arc<dyn AuthRepository>,
    pub jwt: AuthJwtState,
    pub config_store: Arc<RuntimeConfigStore>,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub audit: Arc<AuditLogger>,
    pub reset_notifier: Arc<dyn PasswordResetNotifier>,
    pub argon2_semaphore: Arc<Semaphore>,
    pub argon2_permit_limit: Arc<Mutex<usize>>,
    pub argon2_acquire_timeout: Duration,
    pub clock: Arc<dyn Clock>,
}

impl AuthState {
    /// Constructs production [`AuthState`] with `Semaphore(argon2_max_concurrency)` (default `2`).
    #[must_use]
    pub fn from_pg(
        pool: PgPool,
        jwt: AuthJwtState,
        config_store: Arc<RuntimeConfigStore>,
        rate_limiter: Arc<RateLimitState>,
        broker: Arc<dyn MessageBroker>,
        audit: Arc<AuditLogger>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let permits = config_store.load().argon2_max_concurrency.max(1);
        Self {
            repo: Arc::new(PgAuthRepository::new(pool)),
            jwt,
            config_store,
            rate_limiter,
            broker,
            audit,
            reset_notifier: Arc::new(NoopPasswordResetNotifier),
            argon2_semaphore: Arc::new(Semaphore::new(permits)),
            argon2_permit_limit: Arc::new(Mutex::new(permits)),
            argon2_acquire_timeout: Duration::from_millis(250),
            clock,
        }
    }

    /// Reconciles live Argon2id semaphore permits with `config_store.load().argon2_max_concurrency`
    /// after `SIGHUP` / `config-reload` (`HRK-G3-03`).
    #[must_use]
    pub fn sync_argon2_concurrency(&self) -> usize {
        let desired = self.config_store.load().argon2_max_concurrency.max(1);
        let mut current = match self.argon2_permit_limit.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if desired > *current {
            let delta = desired.saturating_sub(*current);
            self.argon2_semaphore.add_permits(delta);
            *current = desired;
        } else {
            while *current > desired {
                let Ok(permit) = self.argon2_semaphore.try_acquire() else {
                    break;
                };
                permit.forget();
                *current = current.saturating_sub(1);
            }
        }
        *current
    }

    pub(super) async fn hash_password(
        &self,
        password: Redacted<String>,
    ) -> Result<String, AppError> {
        let _ = self.sync_argon2_concurrency();
        hash_password_blocking(
            &self.argon2_semaphore,
            self.argon2_acquire_timeout,
            password,
        )
        .await
    }

    pub(super) async fn verify_password(
        &self,
        password: Redacted<String>,
        phc_hash: String,
    ) -> Result<bool, AppError> {
        let _ = self.sync_argon2_concurrency();
        verify_password_blocking(
            &self.argon2_semaphore,
            self.argon2_acquire_timeout,
            password,
            phc_hash,
        )
        .await
    }

    pub(super) async fn dummy_verify_timing_safe(
        &self,
        password: Redacted<String>,
    ) -> Result<(), AppError> {
        let _ = self.sync_argon2_concurrency();
        dummy_verify_timing_safe(
            &self.argon2_semaphore,
            self.argon2_acquire_timeout,
            password,
        )
        .await
    }
}

/// Mounts all `/api/v1/auth/*` routes (`api-design.md` §3.2 A).
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    AuthState: FromRef<S>,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
{
    Router::new()
        .route("/api/v1/auth/config", get(get_auth_config))
        .route("/api/v1/auth/register", post(register))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/refresh", post(refresh))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/password/change", post(change_password))
        .route("/api/v1/auth/password/forgot", post(forgot_password))
        .route("/api/v1/auth/password/reset", post(reset_password))
}

pub(super) fn issue_session_access_token(
    state: &AuthState,
    user_id: Uuid,
    device_id: Uuid,
    session_ver: u32,
    req_id: &RequestId,
) -> Result<Redacted<String>, HttpError> {
    state
        .jwt
        .jwt_codec
        .issue_access_token(
            user_id,
            device_id,
            session_ver,
            state.clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))
}

pub(super) fn unauthenticated_err(req_id: &RequestId) -> HttpError {
    HttpError::with_request_id(
        AppError::Auth {
            code: ErrorCode::Unauthenticated,
        },
        req_id.0.clone(),
    )
}

pub(super) async fn publish_revocations_and_mark_cache(
    state: &AuthState,
    user_id: Uuid,
    revoked: &[RevokedDeviceVersion],
    reason: &str,
) {
    for item in revoked {
        state.jwt.mark_revoked(item.device_id, item.session_ver);
        if let Err(err) = state
            .broker
            .publish(
                BrokerTopic::SessionRevocations,
                BrokerEvent::SessionRevoked(SessionRevokedSignal {
                    user_id,
                    device_id: item.device_id,
                    revoked_session_ver: item.session_ver,
                    reason: reason.to_owned(),
                }),
            )
            .await
        {
            tracing::warn!(
                service = "gateway",
                device_id = %item.device_id,
                error_code = err.error_code().as_str(),
                "failed to publish auth session revocation event"
            );
        }
    }
}

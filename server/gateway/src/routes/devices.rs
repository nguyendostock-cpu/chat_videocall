//! Device listing, push-token update & device revocation routes (`WP-02`, `US-002`, `US-021`, `US-022`).

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::{FromRef, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::Redacted;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker, SessionRevokedSignal};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::{ClientIp, TrustedProxies};

/// Maximum length for APNs / `PushKit` / FCM push tokens.
const MAX_PUSH_TOKEN_LEN: usize = 4_096;

/// Database projection for an active user device.
#[derive(Debug, Clone, FromRow)]
pub struct DeviceRow {
    pub id: Uuid,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    pub last_seen_at: DateTime<Utc>,
}

/// Public JSON representation of a device (`GET /api/v1/devices`).
#[derive(Debug, Clone, Serialize)]
pub struct DeviceDto {
    pub device_id: Uuid,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    pub last_seen_at: DateTime<Utc>,
    pub is_current: bool,
}

/// Response payload for `GET /api/v1/devices`.
#[derive(Debug, Clone, Serialize)]
pub struct ListDevicesResponse {
    pub devices: Vec<DeviceDto>,
}

/// Request payload for `PUT /api/v1/devices/current/push-token`.
#[derive(Clone, Deserialize)]
pub struct UpdatePushTokenRequest {
    pub push_token: Option<String>,
    pub voip_push_token: Option<String>,
}

impl fmt::Debug for UpdatePushTokenRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpdatePushTokenRequest")
            .field("has_push_token", &self.push_token.is_some())
            .field("has_voip_push_token", &self.voip_push_token.is_some())
            .finish()
    }
}

/// Storage abstraction for device management routes.
#[async_trait]
pub trait DevicesRepository: Send + Sync + fmt::Debug {
    /// Lists all active (non-revoked) devices belonging to `user_id`.
    async fn list_active_devices(&self, user_id: Uuid) -> Result<Vec<DeviceRow>, AppError>;

    /// Updates push / `VoIP` push tokens for the caller's active device.
    async fn update_push_tokens(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        push_token: Option<&str>,
        voip_push_token: Option<&str>,
    ) -> Result<bool, AppError>;

    /// Atomically revokes `target_device_id` owned by `user_id`, inserts `revoked_device_events`,
    /// and returns `Some(revoked_session_ver)` or `None` if not found / already revoked.
    async fn revoke_device(
        &self,
        user_id: Uuid,
        target_device_id: Uuid,
        reason: &str,
    ) -> Result<Option<u32>, AppError>;
}

/// PostgreSQL-backed [`DevicesRepository`] using runtime `sqlx::query` / `sqlx::query_as`.
#[derive(Debug, Clone)]
pub struct PgDevicesRepository {
    pool: PgPool,
}

impl PgDevicesRepository {
    /// Creates a new `PostgreSQL` device repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl DevicesRepository for PgDevicesRepository {
    async fn list_active_devices(&self, user_id: Uuid) -> Result<Vec<DeviceRow>, AppError> {
        sqlx::query_as::<_, DeviceRow>(
            "SELECT id, device_name, platform, app_version, last_seen_at
             FROM user_devices
             WHERE user_id = $1 AND revoked_at IS NULL
             ORDER BY last_seen_at DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn update_push_tokens(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        push_token: Option<&str>,
        voip_push_token: Option<&str>,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "UPDATE user_devices
             SET push_token = COALESCE($3, push_token),
                 voip_push_token = COALESCE($4, voip_push_token),
                 last_seen_at = NOW()
             WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
        )
        .bind(device_id)
        .bind(user_id)
        .bind(push_token)
        .bind(voip_push_token)
        .execute(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(result.rows_affected() > 0)
    }

    async fn revoke_device(
        &self,
        user_id: Uuid,
        target_device_id: Uuid,
        reason: &str,
    ) -> Result<Option<u32>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let old_ver: Option<(i32,)> = sqlx::query_as(
            "UPDATE user_devices
             SET revoked_at = NOW(),
                 refresh_token_hash = NULL,
                 session_ver = session_ver + 1
             WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL
             RETURNING session_ver - 1",
        )
        .bind(target_device_id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let Some((revoked_sver_i32,)) = old_ver else {
            tx.rollback()
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
            return Ok(None);
        };

        sqlx::query(
            "INSERT INTO revoked_device_events (
                device_id, user_id, revoked_session_ver, reason, expires_at
             ) VALUES ($1, $2, $3, $4, NOW() + INTERVAL '15 minutes')",
        )
        .bind(target_device_id)
        .bind(user_id)
        .bind(revoked_sver_i32)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let revoked_sver = u32::try_from(revoked_sver_i32).unwrap_or(1);
        Ok(Some(revoked_sver))
    }
}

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

    let devices = rows
        .into_iter()
        .map(|row| DeviceDto {
            is_current: row.id == principal.device_id,
            device_id: row.id,
            device_name: row.device_name,
            platform: row.platform,
            app_version: row.app_version,
            last_seen_at: row.last_seen_at,
        })
        .collect();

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

    let push_token = body.push_token.map(Redacted::new);
    let voip_token = body.voip_push_token.map(Redacted::new);

    if push_token.is_none() && voip_token.is_none() {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "at least one of push_token or voip_push_token must be provided"
                    .to_owned(),
            },
            req_id.0,
        ));
    }

    if push_token
        .as_ref()
        .is_some_and(|t| t.expose().is_empty() || t.expose().len() > MAX_PUSH_TOKEN_LEN)
        || voip_token
            .as_ref()
            .is_some_and(|t| t.expose().is_empty() || t.expose().len() > MAX_PUSH_TOKEN_LEN)
    {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "push token length out of bounds".to_owned(),
            },
            req_id.0,
        ));
    }

    let updated = state
        .repo
        .update_push_tokens(
            principal.user_id,
            principal.device_id,
            push_token.as_ref().map(|t| t.expose().as_str()),
            voip_token.as_ref().map(|t| t.expose().as_str()),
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

    // 1. Close 0ms blind window on HTTP REST & WebSocket handshake (`moka` RAM cache).
    state.jwt.mark_revoked(target_device_id, old_sver);

    // 2. Notify active WebSocket connections (`ForceLogout` <= 3s via `WsHub`).
    let _ = state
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
        .await;

    // 3. Persist immutable Zero-PII audit record.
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use axum::Router;
    use axum::body::Body;
    use axum::extract::FromRef;
    use axum::http::{Method, Request, StatusCode, header};
    use chrono::{TimeZone, Utc};
    use tower::ServiceExt as _;
    use uuid::Uuid;

    use chat_common::clock::{Clock as _, FixedClock};
    use chat_common::error::AppError;
    use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
    use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};

    use super::{DeviceRow, DevicesRepository, DevicesState, router};
    use crate::audit::{AuditLogger, InMemoryAuditSink};
    use crate::middleware::auth_jwt::AuthJwtState;
    use crate::middleware::rate_limit::RateLimitState;
    use crate::middleware::real_ip::TrustedProxies;
    use crate::ws::session::MokaSessionRevocationCache;

    #[derive(Debug, Default)]
    struct InMemoryDevicesRepo {
        devices: Mutex<HashMap<Uuid, (Uuid, u32, bool, DeviceRow)>>,
    }

    #[async_trait]
    impl DevicesRepository for InMemoryDevicesRepo {
        async fn list_active_devices(&self, user_id: Uuid) -> Result<Vec<DeviceRow>, AppError> {
            let guard = self.devices.lock().unwrap();
            Ok(guard
                .values()
                .filter(|(uid, _, revoked, _)| *uid == user_id && !revoked)
                .map(|(_, _, _, row)| row.clone())
                .collect())
        }

        async fn update_push_tokens(
            &self,
            user_id: Uuid,
            device_id: Uuid,
            _push_token: Option<&str>,
            _voip_push_token: Option<&str>,
        ) -> Result<bool, AppError> {
            let guard = self.devices.lock().unwrap();
            Ok(guard
                .get(&device_id)
                .is_some_and(|(uid, _, revoked, _)| *uid == user_id && !revoked))
        }

        async fn revoke_device(
            &self,
            user_id: Uuid,
            target_device_id: Uuid,
            _reason: &str,
        ) -> Result<Option<u32>, AppError> {
            let mut guard = self.devices.lock().unwrap();
            let Some((uid, sver, revoked, _)) = guard.get_mut(&target_device_id) else {
                return Ok(None);
            };
            if *uid != user_id || *revoked {
                return Ok(None);
            }
            let old = *sver;
            *revoked = true;
            *sver += 1;
            Ok(Some(old))
        }
    }

    #[derive(Clone)]
    struct TestAppState {
        devices: DevicesState,
        jwt: AuthJwtState,
        trusted: TrustedProxies,
    }

    impl FromRef<TestAppState> for DevicesState {
        fn from_ref(input: &TestAppState) -> Self {
            input.devices.clone()
        }
    }

    impl FromRef<TestAppState> for AuthJwtState {
        fn from_ref(input: &TestAppState) -> Self {
            input.jwt.clone()
        }
    }

    impl FromRef<TestAppState> for TrustedProxies {
        fn from_ref(input: &TestAppState) -> Self {
            input.trusted.clone()
        }
    }

    #[tokio::test]
    async fn delete_device_marks_moka_revoked_publishes_force_logout_and_writes_audit() {
        // Arrange
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let clock = Arc::new(FixedClock::new(start));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [15_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let jwt = AuthJwtState::new(
            codec,
            Arc::new(MokaSessionRevocationCache::default()),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        );
        let broker = Arc::new(InProcessBroker::default());
        let mut sub = broker
            .subscribe(BrokerTopic::SessionRevocations)
            .await
            .unwrap();
        let audit_sink = Arc::new(InMemoryAuditSink::default());
        let audit = Arc::new(AuditLogger::new(
            Arc::clone(&audit_sink) as Arc<_>,
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
            [1_u8; 32],
        ));

        let user_id = Uuid::now_v7();
        let current_dev = Uuid::now_v7();
        let target_dev = Uuid::now_v7();

        let repo = Arc::new(InMemoryDevicesRepo::default());
        {
            let mut guard = repo.devices.lock().unwrap();
            guard.insert(
                current_dev,
                (
                    user_id,
                    1,
                    false,
                    DeviceRow {
                        id: current_dev,
                        device_name: "Laptop".to_owned(),
                        platform: "LINUX".to_owned(),
                        app_version: "0.1.0".to_owned(),
                        last_seen_at: start,
                    },
                ),
            );
            guard.insert(
                target_dev,
                (
                    user_id,
                    2,
                    false,
                    DeviceRow {
                        id: target_dev,
                        device_name: "Phone".to_owned(),
                        platform: "ANDROID".to_owned(),
                        app_version: "0.1.0".to_owned(),
                        last_seen_at: start,
                    },
                ),
            );
        }

        let devices_state = DevicesState {
            repo,
            jwt: jwt.clone(),
            rate_limiter: Arc::new(RateLimitState::new()),
            broker,
            audit,
        };
        let app_state = TestAppState {
            devices: devices_state,
            jwt: jwt.clone(),
            trusted: TrustedProxies::loopback_only(),
        };
        let app: Router = router().with_state(app_state);

        let token = jwt
            .jwt_codec
            .issue_access_token(
                user_id,
                current_dev,
                1,
                clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .unwrap();

        // Act
        let req = Request::builder()
            .method(Method::DELETE)
            .uri(format!("/api/v1/devices/{target_dev}"))
            .header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        let broker_msg = sub.recv().await.unwrap();

        // Assert
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        assert!(jwt.is_revoked(target_dev, 2));
        assert!(!jwt.is_revoked(current_dev, 1));
        assert!(matches!(
            broker_msg.event,
            BrokerEvent::SessionRevoked(sig)
                if sig.device_id == target_dev && sig.revoked_session_ver == 2
        ));
        assert_eq!(audit_sink.snapshot().len(), 1);
    }
}

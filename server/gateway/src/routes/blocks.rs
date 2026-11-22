//! User blocking foundation routes (`GET/POST/DELETE /api/v1/users/blocks`, `G1-D3`, `WP-06`)
//! and bidirectional [`UserBlockChecker`] for 1-1 direct messaging flows.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::{FromRef, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use tokio::sync::Mutex;
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::{ClientIp, TrustedProxies};

/// SQL: Bidirectional block lookup between two users (`user_blocks` PK + `idx_user_blocks_blocked_id`).
pub const SQL_IS_BLOCKED_EITHER_WAY: &str = "\
SELECT 1 \
FROM user_blocks \
WHERE (blocker_id = $1 AND blocked_id = $2) \
   OR (blocker_id = $2 AND blocked_id = $1) \
LIMIT 1";

/// SQL: List all users blocked by `blocker_id`.
pub const SQL_LIST_BLOCKED_USERS: &str = "\
SELECT u.id AS user_id, \
       u.username, \
       u.display_name, \
       b.created_at AS blocked_at \
FROM user_blocks b \
INNER JOIN users u ON u.id = b.blocked_id \
WHERE b.blocker_id = $1 \
  AND u.status <> 'DELETED' \
ORDER BY b.created_at DESC, u.id ASC";

/// SQL: Verify target user exists and is not deleted before inserting into `user_blocks`.
pub const SQL_CHECK_ACTIVE_TARGET_USER: &str = "\
SELECT 1 \
FROM users \
WHERE id = $1 AND status <> 'DELETED'";

/// SQL: Idempotent insert into `user_blocks` returning `created_at`.
pub const SQL_UPSERT_USER_BLOCK: &str = "\
INSERT INTO user_blocks (blocker_id, blocked_id, created_at) \
VALUES ($1, $2, $3) \
ON CONFLICT (blocker_id, blocked_id) \
DO UPDATE SET blocker_id = EXCLUDED.blocker_id \
RETURNING created_at";

/// SQL: Delete block relation `(blocker_id, blocked_id)`.
pub const SQL_DELETE_USER_BLOCK: &str = "\
DELETE FROM user_blocks \
WHERE blocker_id = $1 AND blocked_id = $2";

/// Single blocked user entry returned by `GET /api/v1/users/blocks` (`api-design.md` §3.2 C).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct BlockedUserDto {
    pub user_id: Uuid,
    pub username: String,
    pub display_name: String,
    pub blocked_at: DateTime<Utc>,
}

/// Response payload for `GET /api/v1/users/blocks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListBlockedUsersResponse {
    pub blocked_users: Vec<BlockedUserDto>,
}

/// Request payload for `POST /api/v1/users/blocks`.
#[derive(Debug, Clone, Deserialize)]
pub struct BlockUserRequest {
    pub blocked_user_id: Uuid,
}

/// Response payload for `POST /api/v1/users/blocks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockUserResponse {
    pub blocked_user_id: Uuid,
    pub blocked_at: DateTime<Utc>,
}

/// Bidirectional block verification contract used by 1-1 conversations & direct messaging (`G1-D3`).
#[async_trait]
pub trait UserBlockChecker: Send + Sync + fmt::Debug {
    /// Returns `true` if `user_a` blocked `user_b` OR `user_b` blocked `user_a`.
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError>;

    /// Rejects with `403 FORBIDDEN` when a block exists in either direction.
    async fn ensure_not_blocked_either_way(
        &self,
        user_a: Uuid,
        user_b: Uuid,
    ) -> Result<(), AppError> {
        if self.is_blocked_either_way(user_a, user_b).await? {
            return Err(AppError::Forbidden);
        }
        Ok(())
    }
}

/// Direct `PostgreSQL` helper checking whether two users have a bidirectional block (`G1-D3`).
pub async fn is_blocked_between_pg(
    pool: &PgPool,
    user_a: Uuid,
    user_b: Uuid,
) -> Result<bool, AppError> {
    if user_a == user_b {
        return Ok(false);
    }
    let row: Option<(i32,)> = sqlx::query_as(SQL_IS_BLOCKED_EITHER_WAY)
        .bind(user_a)
        .bind(user_b)
        .fetch_optional(pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(row.is_some())
}

/// Enforces bidirectional `user_blocks` guard for 1-1 direct message sending (`G1-D3`).
pub async fn assert_direct_message_allowed(
    checker: &dyn UserBlockChecker,
    sender_id: Uuid,
    peer_id: Uuid,
) -> Result<(), AppError> {
    checker
        .ensure_not_blocked_either_way(sender_id, peer_id)
        .await
}

/// Persistence boundary for `/api/v1/users/blocks`.
#[async_trait]
pub trait BlocksRepository: UserBlockChecker {
    /// Lists all users blocked by `blocker_id`.
    async fn list_blocks(&self, blocker_id: Uuid) -> Result<Vec<BlockedUserDto>, AppError>;

    /// Persists a block `(blocker_id, blocked_id)` idempotently after validating target existence.
    async fn block_user(
        &self,
        blocker_id: Uuid,
        blocked_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<DateTime<Utc>, AppError>;

    /// Removes a block `(blocker_id, blocked_id)` idempotently. Returns `true` if a row existed.
    async fn unblock_user(&self, blocker_id: Uuid, blocked_id: Uuid) -> Result<bool, AppError>;
}

/// `PostgreSQL` 18 implementation of [`BlocksRepository`] and [`UserBlockChecker`].
#[derive(Debug, Clone)]
pub struct PgBlocksRepository {
    pool: PgPool,
}

impl PgBlocksRepository {
    /// Creates a new `PostgreSQL` blocks repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl UserBlockChecker for PgBlocksRepository {
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError> {
        is_blocked_between_pg(&self.pool, user_a, user_b).await
    }
}

#[async_trait]
impl BlocksRepository for PgBlocksRepository {
    async fn list_blocks(&self, blocker_id: Uuid) -> Result<Vec<BlockedUserDto>, AppError> {
        sqlx::query_as::<_, BlockedUserDto>(SQL_LIST_BLOCKED_USERS)
            .bind(blocker_id)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn block_user(
        &self,
        blocker_id: Uuid,
        target_user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<DateTime<Utc>, AppError> {
        if blocker_id == target_user_id {
            return Err(AppError::InvalidInput {
                message: "Cannot block yourself".to_owned(),
            });
        }

        let target_exists: Option<(i32,)> = sqlx::query_as(SQL_CHECK_ACTIVE_TARGET_USER)
            .bind(target_user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        if target_exists.is_none() {
            return Err(AppError::NotFound);
        }

        let (blocked_at,): (DateTime<Utc>,) = sqlx::query_as(SQL_UPSERT_USER_BLOCK)
            .bind(blocker_id)
            .bind(target_user_id)
            .bind(now)
            .fetch_one(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(blocked_at)
    }

    async fn unblock_user(&self, blocker_id: Uuid, target_user_id: Uuid) -> Result<bool, AppError> {
        if blocker_id == target_user_id {
            return Err(AppError::InvalidInput {
                message: "Cannot unblock yourself".to_owned(),
            });
        }
        let res = sqlx::query(SQL_DELETE_USER_BLOCK)
            .bind(blocker_id)
            .bind(target_user_id)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(res.rows_affected() > 0)
    }
}

/// Minimal user directory record stored inside [`InMemoryBlocksRepository`].
#[derive(Debug, Clone)]
pub struct InMemoryBlockUser {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
}

#[derive(Debug, Default)]
struct InMemoryBlocksInner {
    users: HashMap<Uuid, InMemoryBlockUser>,
    blocks: HashMap<(Uuid, Uuid), DateTime<Utc>>,
    deleted_users: HashSet<Uuid>,
}

/// Deterministic in-memory implementation of [`BlocksRepository`] and [`UserBlockChecker`].
#[derive(Debug, Default)]
pub struct InMemoryBlocksRepository {
    inner: Mutex<InMemoryBlocksInner>,
}

impl InMemoryBlocksRepository {
    /// Creates an empty in-memory blocks repository.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an active user for unit tests.
    pub async fn register_user(&self, id: Uuid, username: &str, display_name: &str) {
        let mut guard = self.inner.lock().await;
        guard.deleted_users.remove(&id);
        guard.users.insert(
            id,
            InMemoryBlockUser {
                id,
                username: username.to_owned(),
                display_name: display_name.to_owned(),
            },
        );
    }
}

#[async_trait]
impl UserBlockChecker for InMemoryBlocksRepository {
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError> {
        if user_a == user_b {
            return Ok(false);
        }
        let guard = self.inner.lock().await;
        Ok(guard.blocks.contains_key(&(user_a, user_b))
            || guard.blocks.contains_key(&(user_b, user_a)))
    }
}

#[async_trait]
impl BlocksRepository for InMemoryBlocksRepository {
    async fn list_blocks(&self, blocker_id: Uuid) -> Result<Vec<BlockedUserDto>, AppError> {
        let guard = self.inner.lock().await;
        let mut out: Vec<BlockedUserDto> = guard
            .blocks
            .iter()
            .filter(|((blocker, blocked), _)| {
                *blocker == blocker_id && !guard.deleted_users.contains(blocked)
            })
            .filter_map(|((_, blocked), blocked_at)| {
                guard.users.get(blocked).map(|user| BlockedUserDto {
                    user_id: user.id,
                    username: user.username.clone(),
                    display_name: user.display_name.clone(),
                    blocked_at: *blocked_at,
                })
            })
            .collect();
        out.sort_by(|a, b| {
            b.blocked_at
                .cmp(&a.blocked_at)
                .then_with(|| a.user_id.cmp(&b.user_id))
        });
        Ok(out)
    }

    async fn block_user(
        &self,
        blocker_id: Uuid,
        target_user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<DateTime<Utc>, AppError> {
        if blocker_id == target_user_id {
            return Err(AppError::InvalidInput {
                message: "Cannot block yourself".to_owned(),
            });
        }
        let mut guard = self.inner.lock().await;
        if !guard.users.contains_key(&target_user_id)
            || guard.deleted_users.contains(&target_user_id)
        {
            return Err(AppError::NotFound);
        }
        let blocked_at = *guard
            .blocks
            .entry((blocker_id, target_user_id))
            .or_insert(now);
        Ok(blocked_at)
    }

    async fn unblock_user(&self, blocker_id: Uuid, target_user_id: Uuid) -> Result<bool, AppError> {
        if blocker_id == target_user_id {
            return Err(AppError::InvalidInput {
                message: "Cannot unblock yourself".to_owned(),
            });
        }
        let mut guard = self.inner.lock().await;
        Ok(guard.blocks.remove(&(blocker_id, target_user_id)).is_some())
    }
}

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

    if body.blocked_user_id.is_nil() || body.blocked_user_id == principal.user_id {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "Cannot block yourself or a nil user ID".to_owned(),
            },
            req_id.0,
        ));
    }

    let now = state.clock.now_utc();
    let blocked_at = state
        .repo
        .block_user(principal.user_id, body.blocked_user_id, now)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    publish_block_sync_event(
        state.broker.as_ref(),
        principal.user_id,
        body.blocked_user_id,
        true,
        now.timestamp_millis(),
    )
    .await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::UserBlocked,
            target_type: Some("users"),
            target_id: Some(body.blocked_user_id),
            metadata: json!({ "is_blocked": true }),
        })
        .await;

    info!(
        service = "gateway",
        request_id = %req_id.0,
        user_id_hash = %state.audit.user_id_hash(principal.user_id),
        "user block persisted and synced"
    );

    Ok((
        StatusCode::CREATED,
        Json(BlockUserResponse {
            blocked_user_id: body.blocked_user_id,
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

    if blocked_user_id.is_nil() || blocked_user_id == principal.user_id {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "Cannot unblock yourself or a nil user ID".to_owned(),
            },
            req_id.0,
        ));
    }

    let now = state.clock.now_utc();
    let _removed = state
        .repo
        .unblock_user(principal.user_id, blocked_user_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    publish_block_sync_event(
        state.broker.as_ref(),
        principal.user_id,
        blocked_user_id,
        false,
        now.timestamp_millis(),
    )
    .await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::UserUnblocked,
            target_type: Some("users"),
            target_id: Some(blocked_user_id),
            metadata: json!({ "is_blocked": false }),
        })
        .await;

    Ok(StatusCode::NO_CONTENT)
}

async fn publish_block_sync_event(
    broker: &dyn MessageBroker,
    blocker_id: Uuid,
    blocked_user_id: Uuid,
    is_blocked: bool,
    updated_at_ms: i64,
) {
    let event = proto::UserBlockSyncEvent {
        blocked_user_id: blocked_user_id.to_string(),
        is_blocked,
        updated_at_ms,
    };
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::body::Body;
    use axum::extract::FromRef;
    use axum::http::{Method, Request, StatusCode, header};
    use chrono::{TimeZone, Utc};
    use serde_json::{Value, json};
    use tower::ServiceExt as _;
    use uuid::Uuid;

    use chat_common::clock::{Clock as _, FixedClock};
    use chat_common::error::ErrorCode;
    use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
    use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};

    use super::{
        BlocksState, InMemoryBlocksRepository, UserBlockChecker as _,
        assert_direct_message_allowed, router,
    };
    use crate::audit::{AuditAction, AuditLogger, InMemoryAuditSink};
    use crate::middleware::auth_jwt::AuthJwtState;
    use crate::middleware::rate_limit::RateLimitState;
    use crate::middleware::real_ip::TrustedProxies;
    use crate::ws::session::MokaSessionRevocationCache;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[derive(Clone)]
    struct TestState {
        blocks: BlocksState,
        jwt: AuthJwtState,
        trusted: TrustedProxies,
    }

    impl FromRef<TestState> for BlocksState {
        fn from_ref(input: &TestState) -> Self {
            input.blocks.clone()
        }
    }

    impl FromRef<TestState> for AuthJwtState {
        fn from_ref(input: &TestState) -> Self {
            input.jwt.clone()
        }
    }

    impl FromRef<TestState> for TrustedProxies {
        fn from_ref(input: &TestState) -> Self {
            input.trusted.clone()
        }
    }

    struct Harness {
        app: Router,
        jwt: AuthJwtState,
        clock: Arc<FixedClock>,
        repo: Arc<InMemoryBlocksRepository>,
        broker: Arc<InProcessBroker>,
        audit_sink: Arc<InMemoryAuditSink>,
    }

    fn build_harness() -> Result<Harness, String> {
        let start = Utc
            .with_ymd_and_hms(2026, 11, 22, 12, 0, 0)
            .single()
            .ok_or_else(|| "invalid UTC date".to_owned())?;
        let clock = Arc::new(FixedClock::new(start));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [31_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let jwt = AuthJwtState::new(
            codec,
            Arc::new(MokaSessionRevocationCache::default()),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        );
        let repo = Arc::new(InMemoryBlocksRepository::new());
        let broker = Arc::new(InProcessBroker::default());
        let audit_sink = Arc::new(InMemoryAuditSink::default());
        let audit = Arc::new(AuditLogger::new(
            Arc::clone(&audit_sink) as Arc<_>,
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
            [5_u8; 32],
        ));
        let blocks = BlocksState {
            repo: Arc::clone(&repo) as Arc<_>,
            rate_limiter: Arc::new(RateLimitState::new()),
            broker: Arc::clone(&broker) as Arc<_>,
            audit,
            clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        };
        let app = router().with_state(TestState {
            blocks,
            jwt: jwt.clone(),
            trusted: TrustedProxies::loopback_only(),
        });
        Ok(Harness {
            app,
            jwt,
            clock,
            repo,
            broker,
            audit_sink,
        })
    }

    fn issue_token(
        jwt: &AuthJwtState,
        clock: &FixedClock,
        user_id: Uuid,
    ) -> Result<String, String> {
        jwt.jwt_codec
            .issue_access_token(
                user_id,
                Uuid::now_v7(),
                1,
                clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .map(|tok| tok.expose().clone())
            .map_err(|err| format!("issue token failed: {err}"))
    }

    #[tokio::test]
    async fn block_unblock_lifecycle_syncs_broker_writes_audit_and_enforces_bidirectional_guard()
    -> TestResult {
        // Arrange
        let harness = build_harness()?;
        let alice = Uuid::now_v7();
        let bob = Uuid::now_v7();
        harness.repo.register_user(alice, "alice", "Alice").await;
        harness.repo.register_user(bob, "bob", "Bob").await;
        let alice_jwt = issue_token(&harness.jwt, &harness.clock, alice)?;
        let mut sub = harness.broker.subscribe(BrokerTopic::User(alice)).await?;

        // Act 1: POST /api/v1/users/blocks (Alice blocks Bob)
        let block_req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/users/blocks")
            .header(header::AUTHORIZATION, format!("Bearer {alice_jwt}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "blocked_user_id": bob }).to_string()))?;
        let block_response = harness.app.clone().oneshot(block_req).await?;
        let sync_block = sub
            .recv()
            .await
            .map_err(|e| format!("broker recv failed: {e:?}"))?;

        // Act 2: GET /api/v1/users/blocks
        let list_req = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/users/blocks")
            .header(header::AUTHORIZATION, format!("Bearer {alice_jwt}"))
            .body(Body::empty())?;
        let list_response = harness.app.clone().oneshot(list_req).await?;
        let list_bytes = axum::body::to_bytes(list_response.into_body(), 16 * 1024).await?;
        let list_json: Value = serde_json::from_slice(&list_bytes)?;

        // Bidirectional check blocks BOTH Alice -> Bob and Bob -> Alice
        let alice_to_bob = assert_direct_message_allowed(harness.repo.as_ref(), alice, bob).await;
        let bob_to_alice = assert_direct_message_allowed(harness.repo.as_ref(), bob, alice).await;

        // Act 3: DELETE /api/v1/users/blocks/{bob}
        let unblock_req = Request::builder()
            .method(Method::DELETE)
            .uri(format!("/api/v1/users/blocks/{bob}"))
            .header(header::AUTHORIZATION, format!("Bearer {alice_jwt}"))
            .body(Body::empty())?;
        let unblock_response = harness.app.oneshot(unblock_req).await?;
        let sync_unblock = sub
            .recv()
            .await
            .map_err(|e| format!("broker recv failed: {e:?}"))?;
        let after_unblock = harness.repo.is_blocked_either_way(bob, alice).await?;

        // Assert
        assert_eq!(block_response.status(), StatusCode::CREATED);
        assert_eq!(list_json["blocked_users"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            list_json["blocked_users"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|item| item.get("username"))
                .and_then(Value::as_str),
            Some("bob")
        );
        assert_eq!(
            alice_to_bob.err().map(|e| e.error_code()),
            Some(ErrorCode::Forbidden)
        );
        assert_eq!(
            bob_to_alice.err().map(|e| e.error_code()),
            Some(ErrorCode::Forbidden)
        );
        assert_eq!(unblock_response.status(), StatusCode::NO_CONTENT);
        assert!(!after_unblock);
        assert!(matches!(
            sync_block.event,
            BrokerEvent::UserBlockSynced(ev) if ev.is_blocked && ev.blocked_user_id == bob.to_string()
        ));
        assert!(matches!(
            sync_unblock.event,
            BrokerEvent::UserBlockSynced(ev) if !ev.is_blocked && ev.blocked_user_id == bob.to_string()
        ));

        let audit_events = harness.audit_sink.snapshot();
        assert_eq!(audit_events.len(), 2);
        assert_eq!(
            audit_events.first().map(|e| e.action),
            Some(AuditAction::UserBlocked)
        );
        assert_eq!(
            audit_events.get(1).map(|e| e.action),
            Some(AuditAction::UserUnblocked)
        );
        Ok(())
    }

    #[tokio::test]
    async fn self_block_is_rejected_with_400_invalid_input() -> TestResult {
        // Arrange
        let harness = build_harness()?;
        let alice = Uuid::now_v7();
        harness.repo.register_user(alice, "alice", "Alice").await;
        let alice_jwt = issue_token(&harness.jwt, &harness.clock, alice)?;

        // Act
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/users/blocks")
            .header(header::AUTHORIZATION, format!("Bearer {alice_jwt}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "blocked_user_id": alice }).to_string()))?;
        let res = harness.app.oneshot(req).await?;
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024).await?;
        let json: Value = serde_json::from_slice(&bytes)?;

        // Assert
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(json["error_code"], ErrorCode::InvalidInput.as_str());
        Ok(())
    }
}

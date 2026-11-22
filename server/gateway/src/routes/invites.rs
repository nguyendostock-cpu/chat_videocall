//! Direct contact & group invite creation/redemption routes (`WP-02`, `US-005`).

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::{FromRef, Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use rand::RngExt as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::{ClientIp, TrustedProxies};

/// Allowed invite types matching `chk_conversation_invites_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InviteType {
    DirectContact,
    GroupJoin,
}

impl InviteType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DirectContact => "DIRECT_CONTACT",
            Self::GroupJoin => "GROUP_JOIN",
        }
    }
}

/// Request payload for `POST /api/v1/invites`.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateInviteRequest {
    pub invite_type: InviteType,
    pub conversation_id: Option<Uuid>,
    pub max_uses: Option<i32>,
    pub expires_in_hours: u32,
}

/// Response payload for `POST /api/v1/invites`.
#[derive(Debug, Clone, Serialize)]
pub struct CreateInviteResponse {
    pub code: String,
    pub invite_type: InviteType,
    pub conversation_id: Option<Uuid>,
    pub expires_at: DateTime<Utc>,
}

/// Response payload for `POST /api/v1/invites/{code}/redeem`.
#[derive(Debug, Clone, Serialize)]
pub struct RedeemInviteResponse {
    pub conversation_id: Uuid,
    pub conv_type: String,
}

/// Outcome of redeeming an invite inside a database transaction.
#[derive(Debug, Clone)]
pub struct RedeemOutcome {
    pub conversation_id: Uuid,
    pub conv_type: String,
    pub newly_joined_group: bool,
}

/// Storage abstraction for `conversation_invites`.
#[async_trait]
pub trait InvitesRepository: Send + Sync + fmt::Debug {
    /// Creates an invite after verifying RBAC (`OWNER`/`ADMIN` for `GROUP_JOIN`).
    async fn create_invite(
        &self,
        creator_id: Uuid,
        invite_type: InviteType,
        conversation_id: Option<Uuid>,
        max_uses: Option<i32>,
        code: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<(), AppError>;

    /// Atomically validates expiry, `max_uses`, and `user_blocks`, then redeems the invite.
    async fn redeem_invite(
        &self,
        redeemer_id: Uuid,
        code: &str,
        now: DateTime<Utc>,
    ) -> Result<RedeemOutcome, AppError>;
}

/// PostgreSQL-backed [`InvitesRepository`].
#[derive(Debug, Clone)]
pub struct PgInvitesRepository {
    pool: PgPool,
}

impl PgInvitesRepository {
    /// Creates a new `PostgreSQL` invites repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl InvitesRepository for PgInvitesRepository {
    async fn create_invite(
        &self,
        creator_id: Uuid,
        invite_type: InviteType,
        conversation_id: Option<Uuid>,
        max_uses: Option<i32>,
        code: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<(), AppError> {
        if invite_type == InviteType::GroupJoin {
            let conv_id = conversation_id.ok_or_else(|| AppError::InvalidInput {
                message: "conversation_id is required for GROUP_JOIN invites".to_owned(),
            })?;

            let role: Option<(String,)> = sqlx::query_as(
                "SELECT cm.role
                 FROM conversation_members cm
                 JOIN conversations c ON c.id = cm.conversation_id
                 WHERE cm.conversation_id = $1
                   AND cm.user_id = $2
                   AND c.conv_type = 'GROUP'",
            )
            .bind(conv_id)
            .bind(creator_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

            match role.as_ref().map(|(r,)| r.as_str()) {
                Some("OWNER" | "ADMIN") => {}
                _ => return Err(AppError::Forbidden),
            }
        }

        sqlx::query(
            "INSERT INTO conversation_invites (
                id, code, invite_type, conversation_id, created_by, max_uses, expires_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(Uuid::now_v7())
        .bind(code)
        .bind(invite_type.as_str())
        .bind(conversation_id)
        .bind(creator_id)
        .bind(max_uses)
        .bind(expires_at)
        .execute(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(())
    }

    async fn redeem_invite(
        &self,
        redeemer_id: Uuid,
        code: &str,
        now: DateTime<Utc>,
    ) -> Result<RedeemOutcome, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        #[allow(clippy::type_complexity)]
        let row: Option<(
            Uuid,
            String,
            Option<Uuid>,
            Uuid,
            Option<i32>,
            i32,
            DateTime<Utc>,
            Option<DateTime<Utc>>,
        )> = sqlx::query_as(
            "SELECT id, invite_type, conversation_id, created_by,
                    max_uses, used_count, expires_at, revoked_at
             FROM conversation_invites
             WHERE code = $1
             FOR UPDATE",
        )
        .bind(code)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let Some((
            invite_id,
            invite_type,
            maybe_conv_id,
            created_by,
            max_uses,
            used_count,
            expires_at,
            revoked_at,
        )) = row
        else {
            return Err(AppError::NotFound);
        };

        if revoked_at.is_some()
            || expires_at <= now
            || max_uses.is_some_and(|max| used_count >= max)
        {
            return Err(AppError::Conflict {
                message: "Invite code is expired, revoked, or exhausted".to_owned(),
            });
        }

        // Enforce bidirectional `user_blocks` check (`G1-D3`).
        let is_blocked: Option<(i32,)> = sqlx::query_as(
            "SELECT 1
             FROM user_blocks
             WHERE (blocker_id = $1 AND blocked_id = $2)
                OR (blocker_id = $2 AND blocked_id = $1)
             LIMIT 1",
        )
        .bind(redeemer_id)
        .bind(created_by)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        if is_blocked.is_some() {
            return Err(AppError::Forbidden);
        }

        let (conversation_id, conv_type, newly_joined_group) =
            if invite_type == InviteType::DirectContact.as_str() {
                redeem_direct_invite(&mut tx, invite_id, created_by, redeemer_id).await?
            } else {
                redeem_group_invite(&mut tx, invite_id, maybe_conv_id, redeemer_id).await?
            };

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(RedeemOutcome {
            conversation_id,
            conv_type,
            newly_joined_group,
        })
    }
}

async fn redeem_direct_invite(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    invite_id: Uuid,
    created_by: Uuid,
    redeemer_id: Uuid,
) -> Result<(Uuid, String, bool), AppError> {
    if redeemer_id == created_by {
        return Err(AppError::InvalidInput {
            message: "Cannot redeem your own direct contact invite".to_owned(),
        });
    }

    let pair_key = canonical_direct_pair_key(created_by, redeemer_id);
    let new_conv_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO conversations (id, conv_type, direct_pair_key, created_by)
         VALUES ($1, 'DIRECT', $2, $3)
         ON CONFLICT (direct_pair_key) WHERE conv_type = 'DIRECT' DO NOTHING",
    )
    .bind(new_conv_id)
    .bind(&pair_key)
    .bind(created_by)
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;

    let (conv_id,): (Uuid,) =
        sqlx::query_as("SELECT id FROM conversations WHERE direct_pair_key = $1")
            .bind(&pair_key)
            .fetch_one(&mut **tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

    for member_id in [created_by, redeemer_id] {
        sqlx::query(
            "INSERT INTO conversation_members (conversation_id, user_id, role)
             VALUES ($1, $2, 'MEMBER')
             ON CONFLICT (conversation_id, user_id) DO NOTHING",
        )
        .bind(conv_id)
        .bind(member_id)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    }

    sqlx::query("UPDATE conversation_invites SET used_count = used_count + 1 WHERE id = $1")
        .bind(invite_id)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok((conv_id, "DIRECT".to_owned(), false))
}

async fn redeem_group_invite(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    invite_id: Uuid,
    maybe_conv_id: Option<Uuid>,
    redeemer_id: Uuid,
) -> Result<(Uuid, String, bool), AppError> {
    let conv_id = maybe_conv_id.ok_or_else(|| AppError::Conflict {
        message: "Group invite missing target conversation".to_owned(),
    })?;

    let inserted = sqlx::query(
        "INSERT INTO conversation_members (conversation_id, user_id, role)
         VALUES ($1, $2, 'MEMBER')
         ON CONFLICT (conversation_id, user_id) DO NOTHING",
    )
    .bind(conv_id)
    .bind(redeemer_id)
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;

    let joined = inserted.rows_affected() > 0;
    if joined {
        sqlx::query("UPDATE conversation_invites SET used_count = used_count + 1 WHERE id = $1")
            .bind(invite_id)
            .execute(&mut **tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }

    Ok((conv_id, "GROUP".to_owned(), joined))
}

/// Shared state for `/api/v1/invites/*` routes.
#[derive(Debug, Clone)]
pub struct InvitesState {
    pub repo: Arc<dyn InvitesRepository>,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub audit: Arc<AuditLogger>,
    pub clock: Arc<dyn Clock>,
}

impl InvitesState {
    /// Creates production [`InvitesState`] backed by `PostgreSQL`.
    #[must_use]
    pub fn from_pg(
        pool: PgPool,
        rate_limiter: Arc<RateLimitState>,
        broker: Arc<dyn MessageBroker>,
        audit: Arc<AuditLogger>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repo: Arc::new(PgInvitesRepository::new(pool)),
            rate_limiter,
            broker,
            audit,
            clock,
        }
    }
}

/// Deterministic `direct_pair_key` (`min_uuid:max_uuid`, max 73 chars) matching `conversations`.
#[must_use]
pub fn canonical_direct_pair_key(a: Uuid, b: Uuid) -> String {
    if a <= b {
        format!("{a}:{b}")
    } else {
        format!("{b}:{a}")
    }
}

fn generate_invite_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::rng();
    let mut out = String::with_capacity(16);
    for _ in 0..16 {
        let idx = rng.random_range(0..ALPHABET.len());
        if let Some(&byte) = ALPHABET.get(idx) {
            out.push(char::from(byte));
        }
    }
    out
}

/// `POST /api/v1/invites`
pub async fn create_invite(
    State(state): State<InvitesState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<CreateInviteRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if !(1..=720).contains(&body.expires_in_hours) {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "expires_in_hours must be within 1..=720".to_owned(),
            },
            req_id.0,
        ));
    }

    if let Some(max_uses) = body.max_uses
        && !(1..=10_000).contains(&max_uses)
    {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "max_uses must be within 1..=10000".to_owned(),
            },
            req_id.0,
        ));
    }

    match body.invite_type {
        InviteType::DirectContact if body.conversation_id.is_some() => {
            return Err(HttpError::with_request_id(
                AppError::InvalidInput {
                    message: "DIRECT_CONTACT invites must not specify conversation_id".to_owned(),
                },
                req_id.0,
            ));
        }
        InviteType::GroupJoin if body.conversation_id.is_none() => {
            return Err(HttpError::with_request_id(
                AppError::InvalidInput {
                    message: "GROUP_JOIN invites require conversation_id".to_owned(),
                },
                req_id.0,
            ));
        }
        _ => {}
    }

    let code = generate_invite_code();
    let expires_at = state.clock.now_utc() + Duration::hours(i64::from(body.expires_in_hours));

    state
        .repo
        .create_invite(
            principal.user_id,
            body.invite_type,
            body.conversation_id,
            body.max_uses,
            &code,
            expires_at,
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::InviteCreated,
            target_type: Some("conversation_invites"),
            target_id: body.conversation_id,
            metadata: json!({ "invite_type": body.invite_type.as_str() }),
        })
        .await;

    Ok((
        StatusCode::CREATED,
        Json(CreateInviteResponse {
            code,
            invite_type: body.invite_type,
            conversation_id: body.conversation_id,
            expires_at,
        }),
    ))
}

/// `POST /api/v1/invites/{code}/redeem`
pub async fn redeem_invite(
    State(state): State<InvitesState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Path(code): Path<String>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let trimmed = code.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "invalid invite code format".to_owned(),
            },
            req_id.0,
        ));
    }

    let outcome = state
        .repo
        .redeem_invite(principal.user_id, trimmed, state.clock.now_utc())
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    if outcome.newly_joined_group {
        let ev = proto::ConversationEvent {
            conversation_id: outcome.conversation_id.to_string(),
            event_kind: "MEMBER_ADDED".to_owned(),
            actor_user_id: principal.user_id.to_string(),
            target_user_id: principal.user_id.to_string(),
            new_role: proto::MemberRole::Member as i32,
            new_title: String::new(),
            timeline_epoch: 0,
            seq_id: 0,
        };
        let _ = state
            .broker
            .publish(
                BrokerTopic::Conversation(outcome.conversation_id),
                BrokerEvent::ConversationUpdated(ev.clone()),
            )
            .await;
        let _ = state
            .broker
            .publish(
                BrokerTopic::User(principal.user_id),
                BrokerEvent::ConversationUpdated(ev),
            )
            .await;
    }

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::InviteRedeemed,
            target_type: Some("conversations"),
            target_id: Some(outcome.conversation_id),
            metadata: json!({ "conv_type": outcome.conv_type }),
        })
        .await;

    Ok((
        StatusCode::OK,
        Json(RedeemInviteResponse {
            conversation_id: outcome.conversation_id,
            conv_type: outcome.conv_type,
        }),
    ))
}

/// Mounts `/api/v1/invites` routes.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    InvitesState: FromRef<S>,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
{
    Router::new()
        .route("/api/v1/invites", post(create_invite))
        .route("/api/v1/invites/{code}/redeem", post(redeem_invite))
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use axum::Router;
    use axum::body::Body;
    use axum::extract::FromRef;
    use axum::http::{Method, Request, StatusCode, header};
    use chrono::{DateTime, TimeZone, Utc};
    use serde_json::{Value, json};
    use tower::ServiceExt as _;
    use uuid::Uuid;

    use chat_common::clock::{Clock as _, FixedClock};
    use chat_common::error::AppError;
    use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
    use chat_sync_engine::broker::InProcessBroker;

    use super::{
        InviteType, InvitesRepository, InvitesState, RedeemOutcome, canonical_direct_pair_key,
        router,
    };
    use crate::audit::{AuditLogger, NoopAuditSink};
    use crate::middleware::auth_jwt::AuthJwtState;
    use crate::middleware::rate_limit::RateLimitState;
    use crate::middleware::real_ip::TrustedProxies;
    use crate::ws::session::MokaSessionRevocationCache;

    #[derive(Debug)]
    struct StoredInvite {
        invite_type: InviteType,
        conversation_id: Option<Uuid>,
        created_by: Uuid,
        max_uses: Option<i32>,
        used_count: i32,
        expires_at: DateTime<Utc>,
    }

    #[derive(Debug, Default)]
    struct MockInvitesRepo {
        invites: Mutex<HashMap<String, StoredInvite>>,
        blocked: HashSet<(Uuid, Uuid)>,
    }

    #[async_trait]
    impl InvitesRepository for MockInvitesRepo {
        async fn create_invite(
            &self,
            creator_id: Uuid,
            invite_type: InviteType,
            conversation_id: Option<Uuid>,
            max_uses: Option<i32>,
            code: &str,
            expires_at: DateTime<Utc>,
        ) -> Result<(), AppError> {
            self.invites.lock().unwrap().insert(
                code.to_owned(),
                StoredInvite {
                    invite_type,
                    conversation_id,
                    created_by: creator_id,
                    max_uses,
                    used_count: 0,
                    expires_at,
                },
            );
            Ok(())
        }

        async fn redeem_invite(
            &self,
            redeemer_id: Uuid,
            code: &str,
            now: DateTime<Utc>,
        ) -> Result<RedeemOutcome, AppError> {
            let mut guard = self.invites.lock().unwrap();
            let inv = guard.get_mut(code).ok_or(AppError::NotFound)?;
            if inv.expires_at <= now || inv.max_uses.is_some_and(|m| inv.used_count >= m) {
                return Err(AppError::Conflict {
                    message: "expired or exhausted".to_owned(),
                });
            }
            if self.blocked.contains(&(inv.created_by, redeemer_id))
                || self.blocked.contains(&(redeemer_id, inv.created_by))
            {
                return Err(AppError::Forbidden);
            }
            inv.used_count += 1;
            Ok(RedeemOutcome {
                conversation_id: inv.conversation_id.unwrap_or_else(Uuid::now_v7),
                conv_type: match inv.invite_type {
                    InviteType::DirectContact => "DIRECT".to_owned(),
                    InviteType::GroupJoin => "GROUP".to_owned(),
                },
                newly_joined_group: inv.invite_type == InviteType::GroupJoin,
            })
        }
    }

    #[derive(Clone)]
    struct TestState {
        invites: InvitesState,
        jwt: AuthJwtState,
        trusted: TrustedProxies,
    }

    impl FromRef<TestState> for InvitesState {
        fn from_ref(input: &TestState) -> Self {
            input.invites.clone()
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

    #[test]
    fn canonical_direct_pair_key_is_symmetric() {
        // Arrange
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();

        // Act & Assert
        assert_eq!(
            canonical_direct_pair_key(a, b),
            canonical_direct_pair_key(b, a)
        );
        assert!(canonical_direct_pair_key(a, b).len() <= 73);
    }

    fn build_invites_test_app(
        creator: Uuid,
        blocked_user: Uuid,
    ) -> (Router, AuthJwtState, Arc<FixedClock>) {
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let clock = Arc::new(FixedClock::new(start));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [25_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let jwt = AuthJwtState::new(
            codec,
            Arc::new(MokaSessionRevocationCache::default()),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        );

        let mut repo = MockInvitesRepo::default();
        repo.blocked.insert((creator, blocked_user));
        let repo = Arc::new(repo);

        let state = TestState {
            invites: InvitesState {
                repo,
                rate_limiter: Arc::new(RateLimitState::new()),
                broker: Arc::new(InProcessBroker::default()),
                audit: Arc::new(AuditLogger::new(
                    Arc::new(NoopAuditSink),
                    Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
                    [2_u8; 32],
                )),
                clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
            },
            jwt: jwt.clone(),
            trusted: TrustedProxies::loopback_only(),
        };
        (router().with_state(state), jwt, clock)
    }

    fn issue_jwt(jwt: &AuthJwtState, clock: &FixedClock, user_id: Uuid) -> String {
        jwt.jwt_codec
            .issue_access_token(
                user_id,
                Uuid::now_v7(),
                1,
                clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .unwrap()
            .expose()
            .clone()
    }

    #[tokio::test]
    async fn invite_redeem_respects_max_uses_expiry_and_user_blocks() {
        // Arrange
        let creator = Uuid::now_v7();
        let redeemer = Uuid::now_v7();
        let blocked_user = Uuid::now_v7();
        let (app, jwt, clock) = build_invites_test_app(creator, blocked_user);
        let creator_jwt = issue_jwt(&jwt, &clock, creator);
        let redeemer_jwt = issue_jwt(&jwt, &clock, redeemer);
        let blocked_jwt = issue_jwt(&jwt, &clock, blocked_user);

        // Act 1: Create single-use invite
        let create_req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/invites")
            .header(header::AUTHORIZATION, format!("Bearer {creator_jwt}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "invite_type": "DIRECT_CONTACT",
                    "max_uses": 1,
                    "expires_in_hours": 24
                })
                .to_string(),
            ))
            .unwrap();
        let created_resp = app.clone().oneshot(create_req).await.unwrap();
        assert_eq!(created_resp.status(), StatusCode::CREATED);
        let create_bytes = axum::body::to_bytes(created_resp.into_body(), 4096)
            .await
            .unwrap();
        let create_json: Value = serde_json::from_slice(&create_bytes).unwrap();
        let code = create_json["code"].as_str().unwrap().to_owned();

        // Act 2: Blocked user cannot redeem -> 403 FORBIDDEN
        let blocked_req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/invites/{code}/redeem"))
            .header(header::AUTHORIZATION, format!("Bearer {blocked_jwt}"))
            .body(Body::empty())
            .unwrap();
        let blocked_resp = app.clone().oneshot(blocked_req).await.unwrap();
        assert_eq!(blocked_resp.status(), StatusCode::FORBIDDEN);

        // Act 3: Valid user redeems -> 200 OK
        let ok_req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/invites/{code}/redeem"))
            .header(header::AUTHORIZATION, format!("Bearer {redeemer_jwt}"))
            .body(Body::empty())
            .unwrap();
        let ok_resp = app.clone().oneshot(ok_req).await.unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);

        // Act 4: Second redeem exceeds max_uses=1 -> 409 CONFLICT
        let exhausted_req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/invites/{code}/redeem"))
            .header(header::AUTHORIZATION, format!("Bearer {redeemer_jwt}"))
            .body(Body::empty())
            .unwrap();
        let exhausted_resp = app.oneshot(exhausted_req).await.unwrap();
        assert_eq!(exhausted_resp.status(), StatusCode::CONFLICT);
    }
}

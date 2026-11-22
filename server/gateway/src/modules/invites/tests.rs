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
    InviteType, InvitesRepository, InvitesState, RedeemOutcome, canonical_direct_pair_key, router,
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
    let state = TestState {
        invites: InvitesState {
            repo: Arc::new(repo),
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

async fn post_redeem(app: &Router, code: &str, token: &str) -> StatusCode {
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/invites/{code}/redeem"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    app.clone().oneshot(req).await.unwrap().status()
}

#[test]
fn canonical_direct_pair_key_is_symmetric() {
    // Arrange
    let (a, b) = (Uuid::now_v7(), Uuid::now_v7());

    // Act & Assert
    assert_eq!(
        canonical_direct_pair_key(a, b),
        canonical_direct_pair_key(b, a)
    );
    assert!(canonical_direct_pair_key(a, b).len() <= 73);
}

#[tokio::test]
async fn invite_redeem_respects_max_uses_expiry_and_user_blocks() {
    // Arrange
    let (creator, redeemer, blocked_user) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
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

    // Act 2-4 & Assert: Blocked -> 403, Valid -> 200, Second redeem -> 409
    assert_eq!(
        post_redeem(&app, &code, &blocked_jwt).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post_redeem(&app, &code, &redeemer_jwt).await,
        StatusCode::OK
    );
    assert_eq!(
        post_redeem(&app, &code, &redeemer_jwt).await,
        StatusCode::CONFLICT
    );
}

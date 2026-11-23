//! Harness builders and request factories for `modules::users` unit tests.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use argon2::password_hash::PasswordHasher as _;
use argon2::{Algorithm, Argon2, Params, Version};
use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Request, header};
use chrono::{DateTime, TimeZone, Utc};
use serde_json::json;
use tokio::sync::Semaphore;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
use chat_sync_engine::broker::{InProcessBroker, MessageBroker};

use crate::audit::{AuditLogger, InMemoryAuditSink};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::middleware::real_ip::TrustedProxies;
use crate::ws::session::MokaSessionRevocationCache;

use super::super::{AccountDeletionDeps, UserProfileDto, UsersRepository, UsersState, router};
use super::store::{MockGroupState, MockUsersRepo};

#[derive(Clone)]
pub(super) struct TestState {
    users: UsersState,
    jwt: AuthJwtState,
    proxies: TrustedProxies,
}

impl FromRef<TestState> for UsersState {
    fn from_ref(input: &TestState) -> Self {
        input.users.clone()
    }
}

impl FromRef<TestState> for AuthJwtState {
    fn from_ref(input: &TestState) -> Self {
        input.jwt.clone()
    }
}

impl FromRef<TestState> for TrustedProxies {
    fn from_ref(input: &TestState) -> Self {
        input.proxies.clone()
    }
}

pub(super) struct DeleteHarness {
    pub(super) app: Router,
    pub(super) token: String,
    pub(super) alice_id: Uuid,
    pub(super) device_1: Uuid,
    pub(super) device_2: Uuid,
    pub(super) group_admin_first: Uuid,
    pub(super) group_member_only: Uuid,
    pub(super) admin_successor: Uuid,
    pub(super) member_successor: Uuid,
    pub(super) repo: Arc<MockUsersRepo>,
    pub(super) jwt: AuthJwtState,
    pub(super) broker: Arc<InProcessBroker>,
    pub(super) audit_sink: Arc<InMemoryAuditSink>,
}

pub(super) async fn build_search_harness() -> (Router, String) {
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let clock: Arc<dyn chat_common::clock::Clock> = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [21_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock),
    );
    let (alice, bob, blocker) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let repo = Arc::new(MockUsersRepo::default());
    {
        let mut g = repo.store.lock().await;
        g.users = vec![
            make_user(alice, "alice", "alice@example.com", "Alice", start),
            make_user(bob, "bob_dev", "bob@example.com", "Bob", start),
            make_user(
                blocker,
                "bob_blocker",
                "blocker@example.com",
                "Blocker",
                start,
            ),
        ];
        g.blocked_pairs.insert((blocker, alice));
    }
    let app = router().with_state(TestState {
        users: UsersState::new(repo, Arc::new(RateLimitState::new())),
        jwt: jwt.clone(),
        proxies: TrustedProxies::loopback_only(),
    });
    let token = jwt
        .jwt_codec
        .issue_access_token(
            alice,
            Uuid::now_v7(),
            1,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap()
        .expose()
        .clone();
    (app, token)
}

pub(super) async fn build_delete_harness() -> DeleteHarness {
    let start = Utc.with_ymd_and_hms(2026, 11, 23, 12, 0, 0).unwrap();
    let clock: Arc<dyn chat_common::clock::Clock> = Arc::new(FixedClock::new(start));
    let (alice_id, device_1, device_2) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let (jwt, token) = build_delete_jwt_and_token(&clock, alice_id, device_1);
    let broker = Arc::new(InProcessBroker::new(32));
    let audit_sink = Arc::new(InMemoryAuditSink::new(64));
    let audit = Arc::new(AuditLogger::new(
        Arc::clone(&audit_sink) as Arc<dyn crate::audit::AuditSink>,
        Arc::clone(&clock),
        [5_u8; 32],
    ));
    let repo = Arc::new(MockUsersRepo::default());
    let (group_admin_first, group_member_only, admin_successor, member_successor) =
        seed_delete_store(&repo, alice_id, device_1, device_2, start).await;

    let deps = AccountDeletionDeps::new(
        Arc::new(Semaphore::new(2)),
        Duration::from_millis(500),
        jwt.clone(),
        Arc::clone(&broker) as Arc<dyn MessageBroker>,
        audit,
        clock,
    );
    let users = UsersState::new(
        Arc::clone(&repo) as Arc<dyn UsersRepository>,
        Arc::new(RateLimitState::new()),
    )
    .with_account_deletion(deps);
    let app = router().with_state(TestState {
        users,
        jwt: jwt.clone(),
        proxies: TrustedProxies::loopback_only(),
    });
    DeleteHarness {
        app,
        token,
        alice_id,
        device_1,
        device_2,
        group_admin_first,
        group_member_only,
        admin_successor,
        member_successor,
        repo,
        jwt,
        broker,
        audit_sink,
    }
}

pub(super) fn delete_me_req(token: &str, password: &str) -> Request<Body> {
    let mut req = Request::builder()
        .method("DELETE")
        .uri("/api/v1/users/me")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "current_password": password }).to_string(),
        ))
        .unwrap();
    req.extensions_mut()
        .insert(axum::extract::ConnectInfo(std::net::SocketAddr::new(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            41000,
        )));
    req
}

fn make_user(
    id: Uuid,
    username: &str,
    email: &str,
    display_name: &str,
    now: DateTime<Utc>,
) -> UserProfileDto {
    UserProfileDto {
        id,
        username: username.to_owned(),
        email: email.to_owned(),
        display_name: display_name.to_owned(),
        avatar_media_id: None,
        created_at: now,
    }
}

fn hash_test_password(pw: &str) -> String {
    let params = Params::new(32_768, 2, 1, None).unwrap();
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    argon2.hash_password(pw.as_bytes()).unwrap().to_string()
}

fn make_group_members(members: &[(Uuid, &str, i64)], start: DateTime<Utc>) -> MockGroupState {
    MockGroupState {
        members: members
            .iter()
            .map(|&(uid, role, offset)| {
                (
                    uid,
                    role.to_owned(),
                    start + chrono::Duration::seconds(offset),
                )
            })
            .collect(),
    }
}

async fn seed_delete_store(
    repo: &MockUsersRepo,
    alice_id: Uuid,
    device_1: Uuid,
    device_2: Uuid,
    start: DateTime<Utc>,
) -> (Uuid, Uuid, Uuid, Uuid) {
    let (admin_succ, newer_admin, member_succ) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let (group_admin_first, group_member_only) = (Uuid::now_v7(), Uuid::now_v7());

    let mut g = repo.store.lock().await;
    g.users.push(make_user(
        alice_id,
        "alice_delete",
        "alice_del@example.com",
        "Alice Delete",
        start,
    ));
    g.password_hashes
        .insert(alice_id, hash_test_password("correct-horse-battery"));
    g.devices
        .insert(alice_id, vec![(device_1, 1, true), (device_2, 3, true)]);
    g.groups.insert(
        group_admin_first,
        make_group_members(
            &[
                (alice_id, "OWNER", 0),
                (member_succ, "MEMBER", 1),
                (admin_succ, "ADMIN", 10),
                (newer_admin, "ADMIN", 20),
            ],
            start,
        ),
    );
    g.groups.insert(
        group_member_only,
        make_group_members(
            &[
                (alice_id, "OWNER", 0),
                (member_succ, "MEMBER", 5),
                (newer_admin, "MEMBER", 15),
            ],
            start,
        ),
    );
    (
        group_admin_first,
        group_member_only,
        admin_succ,
        member_succ,
    )
}

fn build_delete_jwt_and_token(
    clock: &Arc<dyn chat_common::clock::Clock>,
    alice_id: Uuid,
    device_1: Uuid,
) -> (AuthJwtState, String) {
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [27_u8; 32],
        "chat-gateway",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(clock),
    );
    let token = jwt
        .jwt_codec
        .issue_access_token(
            alice_id,
            device_1,
            1,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap()
        .expose()
        .clone();
    (jwt, token)
}

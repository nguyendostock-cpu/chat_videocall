use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use argon2::password_hash::PasswordHasher as _;
use argon2::{Algorithm, Argon2, Params, Version};
use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Request, StatusCode, header};
use chrono::{DateTime, TimeZone, Utc};
use serde_json::{Value, json};
use tokio::sync::{Mutex, Semaphore};
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::AppError;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker};

use super::{
    AccountDeletionDeps, DeleteAccountOutcome, DeleteAccountParams, RevokedUserDevice,
    UserProfileDto, UserSearchItemDto, UsersRepository, UsersState, build_anonymized_identity,
    build_like_search_pattern, router, select_group_successor, verify_argon2_password_sync,
};
use crate::audit::{AuditAction, AuditLogger, InMemoryAuditSink};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::middleware::real_ip::TrustedProxies;
use crate::ws::session::MokaSessionRevocationCache;

#[derive(Debug, Clone)]
struct MockGroupState {
    members: Vec<(Uuid, String, DateTime<Utc>)>,
}

#[derive(Debug, Default)]
struct MockUsersStore {
    users: Vec<UserProfileDto>,
    password_hashes: HashMap<Uuid, String>,
    deleted_users: HashSet<Uuid>,
    devices: HashMap<Uuid, Vec<(Uuid, u32, bool)>>, // (device_id, session_ver, has_push)
    groups: HashMap<Uuid, MockGroupState>,
    blocked_pairs: HashSet<(Uuid, Uuid)>,
}

#[derive(Debug, Default)]
struct MockUsersRepo {
    store: Mutex<MockUsersStore>,
}

#[async_trait]
impl UsersRepository for MockUsersRepo {
    async fn get_me(&self, user_id: Uuid) -> Result<Option<UserProfileDto>, AppError> {
        let g = self.store.lock().await;
        if g.deleted_users.contains(&user_id) {
            return Ok(None);
        }
        Ok(g.users.iter().find(|u| u.id == user_id).cloned())
    }

    async fn update_me(
        &self,
        user_id: Uuid,
        display_name: Option<&str>,
        avatar_media_id: Option<Uuid>,
    ) -> Result<Option<UserProfileDto>, AppError> {
        let mut g = self.store.lock().await;
        if g.deleted_users.contains(&user_id) {
            return Ok(None);
        }
        let found = g.users.iter_mut().find(|u| u.id == user_id);
        let Some(user) = found else {
            return Ok(None);
        };
        if let Some(name) = display_name {
            user.display_name = name.to_owned();
        }
        if let Some(avatar) = avatar_media_id {
            user.avatar_media_id = Some(avatar);
        }
        Ok(Some(user.clone()))
    }

    async fn search_users(
        &self,
        searcher_id: Uuid,
        escaped_like_pattern: &str,
        limit: i64,
    ) -> Result<Vec<UserSearchItemDto>, AppError> {
        let g = self.store.lock().await;
        let needle = escaped_like_pattern.trim_matches('%').replace('\\', "");
        let max_items = usize::try_from(limit).unwrap_or(20);
        Ok(g.users
            .iter()
            .filter(|u| u.id != searcher_id && !g.deleted_users.contains(&u.id))
            .filter(|u| {
                !g.blocked_pairs.contains(&(u.id, searcher_id))
                    && !g.blocked_pairs.contains(&(searcher_id, u.id))
            })
            .filter(|u| u.username.to_ascii_lowercase().contains(&needle))
            .take(max_items)
            .map(|u| UserSearchItemDto {
                id: u.id,
                username: u.username.clone(),
                display_name: u.display_name.clone(),
                avatar_media_id: u.avatar_media_id,
            })
            .collect())
    }

    async fn get_password_hash(&self, user_id: Uuid) -> Result<Option<String>, AppError> {
        let g = self.store.lock().await;
        if g.deleted_users.contains(&user_id) {
            return Ok(None);
        }
        Ok(g.password_hashes.get(&user_id).cloned())
    }

    async fn delete_account_and_revoke(
        &self,
        params: DeleteAccountParams,
    ) -> Result<Option<DeleteAccountOutcome>, AppError> {
        let mut g = self.store.lock().await;
        if g.deleted_users.contains(&params.user_id) {
            return Ok(None);
        }
        let Some(user) = g.users.iter_mut().find(|u| u.id == params.user_id) else {
            return Ok(None);
        };
        user.username = params.anonymized_username;
        user.email = params.anonymized_email;
        user.display_name = "Deleted User".to_owned();
        user.avatar_media_id = None;
        g.password_hashes
            .insert(params.user_id, "!DELETED!".to_owned());
        g.deleted_users.insert(params.user_id);

        let mut transferred_group_count = 0_usize;
        for grp in g.groups.values_mut() {
            let is_owner = grp
                .members
                .iter()
                .any(|(uid, role, _)| *uid == params.user_id && role == "OWNER");
            if is_owner {
                let snapshot: Vec<(Uuid, &str, DateTime<Utc>)> = grp
                    .members
                    .iter()
                    .map(|(uid, r, ts)| (*uid, r.as_str(), *ts))
                    .collect();
                if let Some(succ) = select_group_successor(params.user_id, &snapshot)
                    && let Some(m) = grp.members.iter_mut().find(|(uid, _, _)| *uid == succ)
                {
                    m.1 = "OWNER".to_owned();
                    transferred_group_count += 1;
                }
            }
            grp.members.retain(|(uid, _, _)| *uid != params.user_id);
        }

        let mut revoked_devices = Vec::new();
        if let Some(devs) = g.devices.get_mut(&params.user_id) {
            for (did, sver, has_push) in devs.iter_mut() {
                revoked_devices.push(RevokedUserDevice {
                    device_id: *did,
                    revoked_session_ver: *sver,
                });
                *sver += 1;
                *has_push = false;
            }
        }
        Ok(Some(DeleteAccountOutcome {
            revoked_devices,
            transferred_group_count,
        }))
    }
}

#[derive(Clone)]
struct TestState {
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

async fn build_search_harness() -> (Router, String) {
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

struct DeleteHarness {
    app: Router,
    token: String,
    alice_id: Uuid,
    device_1: Uuid,
    device_2: Uuid,
    group_admin_first: Uuid,
    group_member_only: Uuid,
    admin_successor: Uuid,
    member_successor: Uuid,
    repo: Arc<MockUsersRepo>,
    jwt: AuthJwtState,
    broker: Arc<InProcessBroker>,
    audit_sink: Arc<InMemoryAuditSink>,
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

async fn build_delete_harness() -> DeleteHarness {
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

fn delete_me_req(token: &str, password: &str) -> Request<Body> {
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

#[test]
fn like_pattern_escapes_sql_wildcards() {
    // Arrange & Act
    let pattern = build_like_search_pattern("Alice_100%\\x");

    // Assert
    assert_eq!(pattern, "%alice\\_100\\%\\\\x%");
}

#[test]
fn anonymized_identity_satisfies_username_constraint_and_successor_priority() {
    // Arrange
    let uid = Uuid::now_v7();
    let t0 = Utc.with_ymd_and_hms(2026, 11, 23, 0, 0, 0).unwrap();
    let owner = Uuid::now_v7();
    let old_member = Uuid::now_v7();
    let old_admin = Uuid::now_v7();
    let new_admin = Uuid::now_v7();

    // Act
    let (uname, email) = build_anonymized_identity(uid);
    let chosen_admin = select_group_successor(
        owner,
        &[
            (owner, "OWNER", t0),
            (old_member, "MEMBER", t0 + chrono::Duration::seconds(1)),
            (new_admin, "ADMIN", t0 + chrono::Duration::seconds(30)),
            (old_admin, "ADMIN", t0 + chrono::Duration::seconds(10)),
        ],
    );
    let chosen_member = select_group_successor(
        owner,
        &[
            (owner, "OWNER", t0),
            (new_admin, "MEMBER", t0 + chrono::Duration::seconds(20)),
            (old_member, "MEMBER", t0 + chrono::Duration::seconds(5)),
        ],
    );

    // Assert
    assert_eq!(uname.len(), 32);
    assert!(uname.starts_with("del_"));
    assert!(
        uname
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    );
    assert!(email.ends_with("@deleted.invalid"));
    assert_eq!(chosen_admin, Some(old_admin));
    assert_eq!(chosen_member, Some(old_member));
    assert!(verify_argon2_password_sync("pw", "!DELETED!").is_err());
}

#[tokio::test]
async fn search_users_hides_blocked_users_and_omits_emails() {
    // Arrange
    let (app, token) = build_search_harness().await;

    // Act
    let req = Request::builder()
        .uri("/api/v1/users/search?username=bob")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();

    // Assert
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024)
        .await
        .unwrap();
    let body_str = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(!body_str.contains("bob@example.com"));
    let json: Value = serde_json::from_str(&body_str).unwrap();
    let arr = json["users"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["username"], "bob_dev");
}

async fn assert_revocations_and_broker(
    h: &DeleteHarness,
    sub: &mut chat_sync_engine::broker::BrokerSubscription,
) {
    assert!(h.jwt.is_revoked(h.device_1, 1));
    assert!(h.jwt.is_revoked(h.device_2, 3));
    let follow_up = Request::builder()
        .uri("/api/v1/users/me")
        .header(header::AUTHORIZATION, format!("Bearer {}", h.token))
        .body(Body::empty())
        .unwrap();
    let blocked_res = h.app.clone().oneshot(follow_up).await.unwrap();
    assert_eq!(blocked_res.status(), StatusCode::UNAUTHORIZED);

    let mut seen_devices = HashSet::new();
    for _ in 0..2 {
        let msg = sub.recv().await.unwrap();
        if let BrokerEvent::SessionRevoked(sig) = msg.event {
            assert_eq!(sig.user_id, h.alice_id);
            assert_eq!(sig.reason, "ACCOUNT_DELETED");
            seen_devices.insert(sig.device_id);
        }
    }
    assert!(seen_devices.contains(&h.device_1));
    assert!(seen_devices.contains(&h.device_2));
}

async fn assert_store_and_audit_anonymized(h: &DeleteHarness) {
    let store = h.repo.store.lock().await;
    assert!(store.deleted_users.contains(&h.alice_id));
    let u = store.users.iter().find(|u| u.id == h.alice_id).unwrap();
    assert!(u.username.starts_with("del_"));
    assert!(u.email.ends_with("@deleted.invalid"));
    let all_push_cleared = store.devices[&h.alice_id].iter().all(|d| !d.2);
    assert!(all_push_cleared);

    let g1 = &store.groups[&h.group_admin_first];
    assert!(
        g1.members
            .iter()
            .any(|m| m.0 == h.admin_successor && m.1 == "OWNER")
    );
    assert!(!g1.members.iter().any(|m| m.0 == h.alice_id));

    let g2 = &store.groups[&h.group_member_only];
    assert!(
        g2.members
            .iter()
            .any(|m| m.0 == h.member_successor && m.1 == "OWNER")
    );

    let audits = h.audit_sink.snapshot();
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].action, AuditAction::AccountDeleted);
    let meta = audits[0].metadata.to_string();
    assert!(!meta.contains("alice_del@example.com"));
    assert!(!meta.contains("correct-horse-battery"));
}

#[tokio::test]
async fn delete_my_account_rejects_wrong_password_and_anonymizes_on_valid_password() {
    // Arrange
    let h = build_delete_harness().await;
    let mut sub = h
        .broker
        .subscribe(BrokerTopic::SessionRevocations)
        .await
        .unwrap();

    // Act 1: wrong password -> 401
    let bad_res = h
        .app
        .clone()
        .oneshot(delete_me_req(&h.token, "wrong-password-123"))
        .await
        .unwrap();
    assert_eq!(bad_res.status(), StatusCode::UNAUTHORIZED);

    // Act 2: empty password -> 400
    let empty_res = h
        .app
        .clone()
        .oneshot(delete_me_req(&h.token, ""))
        .await
        .unwrap();
    assert_eq!(empty_res.status(), StatusCode::BAD_REQUEST);

    // Act 3: valid password -> 204
    let ok_res = h
        .app
        .clone()
        .oneshot(delete_me_req(&h.token, "correct-horse-battery"))
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::NO_CONTENT);

    // Assert
    assert_revocations_and_broker(&h, &mut sub).await;
    assert_store_and_audit_anonymized(&h).await;
}

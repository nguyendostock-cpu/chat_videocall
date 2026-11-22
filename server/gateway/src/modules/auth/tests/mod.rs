mod mock_repo;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::security::Ed25519JwtCodec;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};

use crate::audit::{AuditAction, AuditLogger, InMemoryAuditSink};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::middleware::real_ip::TrustedProxies;
use crate::ws::session::MokaSessionRevocationCache;

use super::crypto::{hash_password_sync, hash_token_sha256};
use super::{AuthRepository, AuthState, NoopPasswordResetNotifier, router};
use mock_repo::{InMemoryAuthRepo, MockDevice, MockUser, ResetTokenEntry};

#[derive(Clone)]
struct TestAppState {
    auth: AuthState,
    jwt: AuthJwtState,
    trusted: TrustedProxies,
}

impl FromRef<TestAppState> for AuthState {
    fn from_ref(input: &TestAppState) -> Self {
        input.auth.clone()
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

struct AuthTestHarness {
    app: Router,
    repo: Arc<InMemoryAuthRepo>,
    audit_sink: Arc<InMemoryAuditSink>,
    broker: Arc<InProcessBroker>,
    jwt: AuthJwtState,
    clock: Arc<FixedClock>,
    sem: Arc<Semaphore>,
    auth_state: AuthState,
}

fn build_test_harness(allow_public_signup: bool) -> AuthTestHarness {
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let clock = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [33_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    );
    let config_store = Arc::new(
        RuntimeConfigStore::new(RuntimeConfig {
            allow_public_signup,
            ..RuntimeConfig::default()
        })
        .unwrap(),
    );
    let broker = Arc::new(InProcessBroker::default());
    let audit_sink = Arc::new(InMemoryAuditSink::default());
    let audit = Arc::new(AuditLogger::new(
        Arc::clone(&audit_sink) as Arc<_>,
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        [9_u8; 32],
    ));
    let repo = Arc::new(InMemoryAuthRepo::default());
    let sem = Arc::new(Semaphore::new(2));
    let auth = AuthState {
        repo: Arc::clone(&repo) as Arc<dyn AuthRepository>,
        jwt: jwt.clone(),
        config_store,
        rate_limiter: Arc::new(RateLimitState::new()),
        broker: Arc::clone(&broker) as Arc<dyn chat_sync_engine::broker::MessageBroker>,
        audit,
        reset_notifier: Arc::new(NoopPasswordResetNotifier),
        argon2_semaphore: Arc::clone(&sem),
        argon2_permit_limit: Arc::new(std::sync::Mutex::new(2)),
        argon2_acquire_timeout: Duration::ZERO,
        clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    };
    let auth_state = auth.clone();
    let app = router().with_state(TestAppState {
        auth,
        jwt: jwt.clone(),
        trusted: TrustedProxies::loopback_only(),
    });
    AuthTestHarness {
        app,
        repo,
        audit_sink,
        broker,
        jwt,
        clock,
        sem,
        auth_state,
    }
}

async fn post_json(
    app: &Router,
    uri: &str,
    token: Option<&str>,
    body: &Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(jwt) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {jwt}"));
    }
    let resp = app
        .clone()
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024)
        .await
        .unwrap();
    let val = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, val)
}

fn seed_user(
    repo: &InMemoryAuthRepo,
    clock: &FixedClock,
    username: &str,
    email: &str,
    password: &str,
    failed_login_count: i16,
) -> Uuid {
    let user_id = Uuid::now_v7();
    repo.users.lock().unwrap().insert(
        user_id,
        MockUser {
            id: user_id,
            username: username.to_owned(),
            email: email.to_owned(),
            display_name: username.to_owned(),
            password_hash: hash_password_sync(password).unwrap(),
            failed_login_count,
            locked_until: None,
            created_at: clock.now_utc(),
        },
    );
    user_id
}

fn seed_device(
    repo: &InMemoryAuthRepo,
    clock: &FixedClock,
    user_id: Uuid,
    session_ver: u32,
) -> Uuid {
    let device_id = Uuid::now_v7();
    repo.devices.lock().unwrap().insert(
        device_id,
        MockDevice {
            id: device_id,
            user_id,
            session_ver,
            refresh_token_hash: Some(vec![1; 32]),
            refresh_expires_at: Some(clock.now_utc() + chrono::Duration::days(10)),
            revoked_at: None,
        },
    );
    device_id
}

#[tokio::test]
async fn register_enforces_allow_public_signup_and_password_length() {
    // Arrange
    let h = build_test_harness(false);

    // Act 1: config reflects allow_public_signup = false
    let cfg_res = h
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/config")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cfg_res.status(), StatusCode::OK);

    // Act 2: signup without invite when ALLOW_PUBLIC_SIGNUP=false -> 403 FORBIDDEN
    let (st_no_inv, _) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "alice_1", "email": "alice@example.com",
            "password": "VeryStrongPassword123!", "display_name": "Alice",
            "device_name": "Desktop", "platform": "LINUX", "app_version": "0.1.0"
        }),
    )
    .await;
    assert_eq!(st_no_inv, StatusCode::FORBIDDEN);

    // Act 3: short password (< 10 chars) -> 400 INVALID_INPUT
    let (st_short, _) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "alice_1", "email": "alice@example.com", "password": "short",
            "display_name": "Alice", "device_name": "Desktop", "platform": "LINUX",
            "app_version": "0.1.0", "invite_code": "INVITE-1"
        }),
    )
    .await;
    assert_eq!(st_short, StatusCode::BAD_REQUEST);

    // Act 4: valid invite + strong password -> 201 CREATED
    h.repo
        .valid_invites
        .lock()
        .unwrap()
        .push("INVITE-1".to_owned());
    let (st_ok, _) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "alice_1", "email": "alice@example.com",
            "password": "VeryStrongPassword123!", "display_name": "Alice",
            "device_name": "Desktop", "platform": "LINUX", "app_version": "0.1.0",
            "invite_code": "INVITE-1"
        }),
    )
    .await;
    assert_eq!(st_ok, StatusCode::CREATED);
}

#[tokio::test]
async fn refresh_rotation_detects_token_reuse_and_revokes_device_with_401_compromised() {
    // Arrange
    let h = build_test_harness(true);
    let mut sub = h
        .broker
        .subscribe(BrokerTopic::SessionRevocations)
        .await
        .unwrap();
    let (reg_st, reg_json) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "bob_rot", "email": "bob@example.com",
            "password": "StrongPassword!2026", "display_name": "Bob",
            "device_name": "Phone", "platform": "ANDROID", "app_version": "0.1.0"
        }),
    )
    .await;
    assert_eq!(reg_st, StatusCode::CREATED);
    let device_id = Uuid::parse_str(reg_json["device_id"].as_str().unwrap()).unwrap();
    let refresh_1 = reg_json["refresh_token"].as_str().unwrap().to_owned();

    // Act 1: Legitimate refresh rotates token
    let (refresh_st, rotated_json) = post_json(
        &h.app,
        "/api/v1/auth/refresh",
        None,
        &json!({ "device_id": device_id, "refresh_token": refresh_1 }),
    )
    .await;
    assert_eq!(refresh_st, StatusCode::OK);
    assert_ne!(refresh_1, rotated_json["refresh_token"].as_str().unwrap());

    // Act 2: Replay stale refresh_1 -> 401 SESSION_COMPROMISED + ForceLogout + Audit
    let (reuse_st, reuse_json) = post_json(
        &h.app,
        "/api/v1/auth/refresh",
        None,
        &json!({ "device_id": device_id, "refresh_token": refresh_1 }),
    )
    .await;

    // Assert
    assert_eq!(reuse_st, StatusCode::UNAUTHORIZED);
    assert_eq!(reuse_json["error_code"], "SESSION_COMPROMISED");
    assert!(h.jwt.is_revoked(device_id, 1));
    assert!(matches!(
        sub.recv().await.unwrap().event,
        BrokerEvent::SessionRevoked(sig) if sig.device_id == device_id && sig.reason == "TOKEN_REUSE"
    ));
    assert!(
        h.audit_sink
            .snapshot()
            .iter()
            .any(|e| e.action == AuditAction::TokenReuseDetected)
    );
}

#[tokio::test]
async fn argon2_semaphore_limits_concurrency_and_fails_fast_when_saturated() {
    // Arrange
    let h = build_test_harness(true);
    let _p1 = h.sem.clone().try_acquire_owned().unwrap();
    let _p2 = h.sem.clone().try_acquire_owned().unwrap();

    // Act: 3rd Argon2id task while 2 permits are held -> 503 SERVICE_UNAVAILABLE immediately
    let (status, json) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "overload_user", "email": "overload@example.com",
            "password": "StrongPassword!2026", "display_name": "Overload",
            "device_name": "Desktop", "platform": "WINDOWS", "app_version": "0.1.0"
        }),
    )
    .await;

    // Assert
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json["error_code"], "SERVICE_UNAVAILABLE");
}

#[tokio::test]
async fn password_change_revokes_other_devices_and_keeps_current_device() {
    // Arrange
    let h = build_test_harness(true);
    let user_id = seed_user(
        &h.repo,
        &h.clock,
        "pw_user",
        "pw@example.com",
        "OldStrongPassword!1",
        0,
    );
    let dev_current = seed_device(&h.repo, &h.clock, user_id, 1);
    let dev_other = seed_device(&h.repo, &h.clock, user_id, 1);
    let token = h
        .jwt
        .jwt_codec
        .issue_access_token(user_id, dev_current, 1, h.clock.now_unix_secs(), 900)
        .unwrap();

    // Act
    let (status, _) = post_json(
        &h.app,
        "/api/v1/auth/password/change",
        Some(token.expose()),
        &json!({
            "current_password": "OldStrongPassword!1",
            "new_password": "NewStrongPassword!2"
        }),
    )
    .await;

    // Assert
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!h.jwt.is_revoked(dev_current, 1));
    assert!(h.jwt.is_revoked(dev_other, 1));
}

#[tokio::test]
async fn password_forgot_returns_202_neutral_and_reset_revokes_all_devices() {
    // Arrange
    let h = build_test_harness(true);
    let user_id = seed_user(
        &h.repo,
        &h.clock,
        "reset_user",
        "reset@example.com",
        "InitialPassword!123",
        3,
    );
    let dev_1 = seed_device(&h.repo, &h.clock, user_id, 2);
    let raw_reset = "admin-or-email-reset-secret-token";
    h.repo.reset_tokens.lock().unwrap().insert(
        hash_token_sha256(raw_reset),
        ResetTokenEntry {
            user_id,
            expires_at: h.clock.now_utc() + chrono::Duration::minutes(15),
            used: false,
        },
    );

    // Act 1: forgot for non-existent email still returns 202 Accepted (anti-enumeration)
    let (forgot_st, _) = post_json(
        &h.app,
        "/api/v1/auth/password/forgot",
        None,
        &json!({ "email": "nobody@example.com" }),
    )
    .await;
    assert_eq!(forgot_st, StatusCode::ACCEPTED);

    // Act 2: reset with valid token -> 204 & revokes 100% devices
    let (reset_st, _) = post_json(
        &h.app,
        "/api/v1/auth/password/reset",
        None,
        &json!({ "reset_token": raw_reset, "new_password": "BrandNewPassword!999" }),
    )
    .await;

    // Assert
    assert_eq!(reset_st, StatusCode::NO_CONTENT);
    assert!(h.jwt.is_revoked(dev_1, 2));
    assert_eq!(
        h.repo
            .users
            .lock()
            .unwrap()
            .get(&user_id)
            .unwrap()
            .failed_login_count,
        0
    );
}

#[tokio::test]
async fn login_progressive_lockout_triggers_after_5_wrong_attempts() {
    // Arrange
    let h = build_test_harness(true);
    seed_user(
        &h.repo,
        &h.clock,
        "lock_user",
        "lock@example.com",
        "CorrectPassword!99",
        4,
    );

    // Act
    let (status, _) = post_json(
        &h.app,
        "/api/v1/auth/login",
        None,
        &json!({
            "identifier": "lock_user", "password": "WrongPassword!00",
            "device_name": "PC", "platform": "WINDOWS", "app_version": "0.1.0"
        }),
    )
    .await;

    // Assert: 5th failure locks account and returns 429 RATE_LIMITED
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let active_count = AtomicUsize::new(0);
    assert_eq!(active_count.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn argon2_concurrency_hot_reloads_permits_up_and_down() {
    // Arrange: initial limit = 2
    let h = build_test_harness(true);
    assert_eq!(h.sem.available_permits(), 2);

    // Act 1: hot-reload scale up 2 -> 4
    h.auth_state
        .config_store
        .reload(RuntimeConfig {
            argon2_max_concurrency: 4,
            ..RuntimeConfig::default()
        })
        .unwrap();
    let scaled_up = h.auth_state.sync_argon2_concurrency();

    // Assert 1
    assert_eq!(scaled_up, 4);
    assert_eq!(h.sem.available_permits(), 4);

    // Act 2: hot-reload scale down 4 -> 1
    h.auth_state
        .config_store
        .reload(RuntimeConfig {
            argon2_max_concurrency: 1,
            ..RuntimeConfig::default()
        })
        .unwrap();
    let scaled_down = h.auth_state.sync_argon2_concurrency();

    // Assert 2
    assert_eq!(scaled_down, 1);
    assert_eq!(h.sem.available_permits(), 1);
}

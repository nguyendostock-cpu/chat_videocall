//! Shared harness and seeding fixtures for `modules::auth` unit tests.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use serde_json::Value;
use tokio::sync::Semaphore;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::security::Ed25519JwtCodec;
use chat_sync_engine::broker::InProcessBroker;

use crate::audit::{AuditLogger, InMemoryAuditSink};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::middleware::real_ip::TrustedProxies;
use crate::ws::session::MokaSessionRevocationCache;

use super::super::crypto::hash_password_sync;
use super::super::{AuthRepository, AuthState, NoopPasswordResetNotifier, router};
use super::mock_repo::{InMemoryAuthRepo, MockDevice, MockUser};

#[derive(Clone)]
pub(super) struct TestAppState {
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

pub(super) struct AuthTestHarness {
    pub(super) app: Router,
    pub(super) repo: Arc<InMemoryAuthRepo>,
    pub(super) audit_sink: Arc<InMemoryAuditSink>,
    pub(super) broker: Arc<InProcessBroker>,
    pub(super) jwt: AuthJwtState,
    pub(super) clock: Arc<FixedClock>,
    pub(super) sem: Arc<Semaphore>,
    pub(super) auth_state: AuthState,
}

pub(super) fn build_test_harness(allow_public_signup: bool) -> AuthTestHarness {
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

pub(super) async fn post_json(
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

pub(super) fn seed_user(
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

pub(super) fn seed_device(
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

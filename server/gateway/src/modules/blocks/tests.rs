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
    BlocksState, InMemoryBlocksRepository, UserBlockChecker as _, assert_direct_message_allowed,
    router,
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

fn issue_token(jwt: &AuthJwtState, clock: &FixedClock, user_id: Uuid) -> Result<String, String> {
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

async fn send_authed(
    app: &Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> Result<axum::response::Response, Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let payload = match body {
        Some(v) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    Ok(app.clone().oneshot(builder.body(payload)?).await?)
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn block_unblock_lifecycle_syncs_broker_writes_audit_and_enforces_bidirectional_guard()
-> TestResult {
    // Arrange
    let harness = build_harness()?;
    let (alice, bob) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.register_user(alice, "alice", "Alice").await;
    harness.repo.register_user(bob, "bob", "Bob").await;
    let alice_jwt = issue_token(&harness.jwt, &harness.clock, alice)?;
    let mut sub = harness.broker.subscribe(BrokerTopic::User(alice)).await?;

    // Act 1: POST /api/v1/users/blocks (Alice blocks Bob)
    let block_response = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/users/blocks",
        &alice_jwt,
        Some(json!({ "blocked_user_id": bob })),
    )
    .await?;
    let sync_block = sub
        .recv()
        .await
        .map_err(|e| format!("broker recv failed: {e:?}"))?;

    // Act 2: GET /api/v1/users/blocks
    let list_response = send_authed(
        &harness.app,
        Method::GET,
        "/api/v1/users/blocks",
        &alice_jwt,
        None,
    )
    .await?;
    let list_bytes = axum::body::to_bytes(list_response.into_body(), 16 * 1024).await?;
    let list_json: Value = serde_json::from_slice(&list_bytes)?;
    let alice_to_bob = assert_direct_message_allowed(harness.repo.as_ref(), alice, bob).await;
    let bob_to_alice = assert_direct_message_allowed(harness.repo.as_ref(), bob, alice).await;

    // Act 3: DELETE /api/v1/users/blocks/{bob}
    let unblock_response = send_authed(
        &harness.app,
        Method::DELETE,
        &format!("/api/v1/users/blocks/{bob}"),
        &alice_jwt,
        None,
    )
    .await?;
    let sync_unblock = sub
        .recv()
        .await
        .map_err(|e| format!("broker recv failed: {e:?}"))?;
    let after_unblock = harness.repo.is_blocked_either_way(bob, alice).await?;

    // Assert
    assert_eq!(block_response.status(), StatusCode::CREATED);
    assert_eq!(list_json["blocked_users"].as_array().map(Vec::len), Some(1));
    assert_eq!(list_json["blocked_users"][0]["username"], "bob");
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
    assert_eq!(audit_events[0].action, AuditAction::UserBlocked);
    assert_eq!(audit_events[1].action, AuditAction::UserUnblocked);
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
    let res = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/users/blocks",
        &alice_jwt,
        Some(json!({ "blocked_user_id": alice })),
    )
    .await?;
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024).await?;
    let json: Value = serde_json::from_slice(&bytes)?;

    // Assert
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json["error_code"], ErrorCode::InvalidInput.as_str());
    Ok(())
}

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

use super::{ConversationsState, InMemoryConversationsRepository, router};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone)]
struct TestState {
    conversations: ConversationsState,
    jwt: AuthJwtState,
}

impl FromRef<TestState> for ConversationsState {
    fn from_ref(input: &TestState) -> Self {
        input.conversations.clone()
    }
}

impl FromRef<TestState> for AuthJwtState {
    fn from_ref(input: &TestState) -> Self {
        input.jwt.clone()
    }
}

struct Harness {
    app: Router,
    jwt: AuthJwtState,
    clock: Arc<FixedClock>,
    repo: Arc<InMemoryConversationsRepository>,
    broker: Arc<InProcessBroker>,
}

fn build_harness() -> Result<Harness, String> {
    let start = Utc
        .with_ymd_and_hms(2026, 11, 22, 12, 0, 0)
        .single()
        .ok_or_else(|| "invalid UTC date".to_owned())?;
    let clock = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [41_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    );
    let repo = Arc::new(InMemoryConversationsRepository::new());
    let broker = Arc::new(InProcessBroker::default());
    let conversations = ConversationsState {
        repo: Arc::clone(&repo) as Arc<_>,
        rate_limiter: Arc::new(RateLimitState::new()),
        broker: Arc::clone(&broker) as Arc<_>,
        clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        sfu_kick_hook: None,
    };
    let app = router().with_state(TestState {
        conversations,
        jwt: jwt.clone(),
    });
    Ok(Harness {
        app,
        jwt,
        clock,
        repo,
        broker,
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

async fn read_json(
    resp: axum::response::Response,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024).await?;
    let val = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)?
    };
    Ok((status, val))
}

async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    jwt: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {jwt}"));
    let req_body = if let Some(val) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(val.to_string())
    } else {
        Body::empty()
    };
    read_json(app.clone().oneshot(builder.body(req_body)?).await?).await
}

async fn setup_test_group(
    harness: &Harness,
    owner: Uuid,
    member_a: Uuid,
) -> Result<(Uuid, String), Box<dyn std::error::Error>> {
    harness.repo.register_user(owner, "owner", "Owner").await;
    harness
        .repo
        .register_user(member_a, "member_a", "Member A")
        .await;
    let owner_jwt = issue_token(&harness.jwt, &harness.clock, owner)?;
    let (create_st, create_json) = send_json(
        &harness.app,
        Method::POST,
        "/api/v1/conversations",
        &owner_jwt,
        Some(json!({
            "conv_type": "GROUP",
            "title": "Core Team",
            "member_user_ids": [member_a]
        })),
    )
    .await?;
    assert_eq!(create_st, StatusCode::CREATED);
    let conv_id = Uuid::parse_str(
        create_json["id"]
            .as_str()
            .ok_or_else(|| "missing conversation id".to_owned())?,
    )?;
    Ok((conv_id, owner_jwt))
}

fn find_member_role(json: &Value, user_id: Uuid) -> Option<&str> {
    json["members"]
        .as_array()?
        .iter()
        .find(|m| m["user_id"] == user_id.to_string())
        .and_then(|m| m["role"].as_str())
}

#[tokio::test]
async fn direct_conversation_deduplicates_pair_key_and_rejects_bidirectional_block_with_403()
-> TestResult {
    // Arrange
    let harness = build_harness()?;
    let (alice, bob, blocked) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    harness.repo.register_user(alice, "alice", "Alice").await;
    harness.repo.register_user(bob, "bob", "Bob").await;
    harness
        .repo
        .register_user(blocked, "blocked", "Blocked")
        .await;
    harness.repo.add_block(blocked, alice).await;
    let alice_jwt = issue_token(&harness.jwt, &harness.clock, alice)?;
    let bob_jwt = issue_token(&harness.jwt, &harness.clock, bob)?;

    // Act
    let (st1, body1) = send_json(
        &harness.app,
        Method::POST,
        "/api/v1/conversations",
        &alice_jwt,
        Some(json!({ "conv_type": "DIRECT", "member_user_ids": [bob] })),
    )
    .await?;
    let (st2, body2) = send_json(
        &harness.app,
        Method::POST,
        "/api/v1/conversations",
        &bob_jwt,
        Some(json!({ "conv_type": "DIRECT", "member_user_ids": [alice] })),
    )
    .await?;
    let (st3, body3) = send_json(
        &harness.app,
        Method::POST,
        "/api/v1/conversations",
        &alice_jwt,
        Some(json!({ "conv_type": "DIRECT", "member_user_ids": [blocked] })),
    )
    .await?;

    // Assert
    assert_eq!(st1, StatusCode::CREATED);
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(body1["id"], body2["id"]);
    assert_eq!(st3, StatusCode::FORBIDDEN);
    assert_eq!(body3["error_code"], ErrorCode::Forbidden.as_str());
    Ok(())
}

#[tokio::test]
async fn group_rbac_enforces_anti_idor_and_atomic_owner_transfer_with_system_events() -> TestResult
{
    // Arrange
    let harness = build_harness()?;
    let (owner, member_a, outsider) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    harness
        .repo
        .register_user(outsider, "outsider", "Outsider")
        .await;
    let (conv_id, owner_jwt) = setup_test_group(&harness, owner, member_a).await?;
    let member_a_jwt = issue_token(&harness.jwt, &harness.clock, member_a)?;
    let outsider_jwt = issue_token(&harness.jwt, &harness.clock, outsider)?;
    let mut conv_sub = harness
        .broker
        .subscribe(BrokerTopic::Conversation(conv_id))
        .await?;

    // Act
    let (idor_st, _) = send_json(
        &harness.app,
        Method::GET,
        &format!("/api/v1/conversations/{conv_id}"),
        &outsider_jwt,
        None,
    )
    .await?;
    let (member_patch_st, _) = send_json(
        &harness.app,
        Method::PATCH,
        &format!("/api/v1/conversations/{conv_id}"),
        &member_a_jwt,
        Some(json!({ "title": "Hijacked" })),
    )
    .await?;
    let (transfer_st, transfer_json) = send_json(
        &harness.app,
        Method::PATCH,
        &format!("/api/v1/conversations/{conv_id}/members/{member_a}"),
        &owner_jwt,
        Some(json!({ "role": "OWNER" })),
    )
    .await?;
    let broker_msg = conv_sub
        .recv()
        .await
        .map_err(|e| format!("broker recv failed: {e:?}"))?;
    let sys_msgs = harness.repo.system_messages(conv_id).await;

    // Assert
    assert_eq!(idor_st, StatusCode::FORBIDDEN);
    assert_eq!(member_patch_st, StatusCode::FORBIDDEN);
    assert_eq!(transfer_st, StatusCode::OK);
    assert_eq!(find_member_role(&transfer_json, owner), Some("ADMIN"));
    assert_eq!(find_member_role(&transfer_json, member_a), Some("OWNER"));
    assert!(matches!(
        broker_msg.event,
        BrokerEvent::ConversationUpdated(_)
    ));
    assert_eq!(sys_msgs.len(), 2);
    assert!(
        sys_msgs
            .iter()
            .all(|m| m.seq_id >= 1 && m.system_event.is_some())
    );
    Ok(())
}

#[tokio::test]
async fn owner_self_leave_requires_successor_when_other_members_remain() -> TestResult {
    // Arrange
    let harness = build_harness()?;
    let (owner, member_a, member_b) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    harness
        .repo
        .register_user(member_b, "member_b", "Member B")
        .await;
    let (conv_id, owner_jwt) = setup_test_group(&harness, owner, member_a).await?;
    let member_b_jwt = issue_token(&harness.jwt, &harness.clock, member_b)?;

    // Act
    let (add_st, _) = send_json(
        &harness.app,
        Method::POST,
        &format!("/api/v1/conversations/{conv_id}/members"),
        &owner_jwt,
        Some(json!({ "user_ids": [member_b] })),
    )
    .await?;
    let (conflict_st, conflict_json) = send_json(
        &harness.app,
        Method::DELETE,
        &format!("/api/v1/conversations/{conv_id}/members/{owner}"),
        &owner_jwt,
        None,
    )
    .await?;
    let (leave_ok_st, _) = send_json(
        &harness.app,
        Method::DELETE,
        &format!("/api/v1/conversations/{conv_id}/members/{owner}?successor_user_id={member_b}"),
        &owner_jwt,
        None,
    )
    .await?;
    let (detail_st, detail_json) = send_json(
        &harness.app,
        Method::GET,
        &format!("/api/v1/conversations/{conv_id}"),
        &member_b_jwt,
        None,
    )
    .await?;

    // Assert
    assert_eq!(add_st, StatusCode::OK);
    assert_eq!(conflict_st, StatusCode::CONFLICT);
    assert_eq!(conflict_json["error_code"], ErrorCode::Conflict.as_str());
    assert_eq!(leave_ok_st, StatusCode::NO_CONTENT);
    assert_eq!(detail_st, StatusCode::OK);
    assert_eq!(find_member_role(&detail_json, member_b), Some("OWNER"));
    Ok(())
}

#[tokio::test]
async fn send_permission_and_member_ids_enforce_membership_and_direct_blocks() -> TestResult {
    use super::ConversationsRepository as _;

    // Arrange
    let harness = build_harness()?;
    let (alice, bob, outsider) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    harness.repo.register_user(alice, "alice", "Alice").await;
    harness.repo.register_user(bob, "bob", "Bob").await;
    harness
        .repo
        .register_user(outsider, "outsider", "Outsider")
        .await;
    let dm = harness
        .repo
        .create_direct(alice, bob, harness.clock.now_utc())
        .await?;
    let conv_id = dm.conversation.id;

    // Act & Assert: member allowed, outsider forbidden, bidirectional block forbidden
    harness.repo.check_send_permission(alice, conv_id).await?;
    assert!(matches!(
        harness.repo.check_send_permission(outsider, conv_id).await,
        Err(chat_common::error::AppError::Forbidden)
    ));
    let ids = harness.repo.list_member_ids(alice, conv_id).await?;
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&alice) && ids.contains(&bob));
    assert!(matches!(
        harness.repo.list_member_ids(outsider, conv_id).await,
        Err(chat_common::error::AppError::Forbidden)
    ));

    harness.repo.add_block(bob, alice).await;
    assert!(matches!(
        harness.repo.check_send_permission(alice, conv_id).await,
        Err(chat_common::error::AppError::Forbidden)
    ));
    Ok(())
}

#[derive(Debug, Default)]
struct RecordingSfuKickHook {
    calls: tokio::sync::Mutex<Vec<(Uuid, Uuid)>>,
}

#[async_trait::async_trait]
impl super::ConversationSfuKickHook for RecordingSfuKickHook {
    async fn kick_participant_from_conversation(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<usize, chat_common::error::AppError> {
        self.calls.lock().await.push((conversation_id, user_id));
        Ok(1)
    }
}

async fn send_delete_member(
    app: &axum::Router,
    conv_id: Uuid,
    member: Uuid,
    token: &str,
) -> axum::response::Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/v1/conversations/{conv_id}/members/{member}"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn remove_member_triggers_sfu_kick_hook_only_on_authorized_removal() -> TestResult {
    use super::ConversationsRepository as _;
    // Arrange
    let repo = Arc::new(InMemoryConversationsRepository::new());
    let broker = Arc::new(InProcessBroker::new(16));
    let clock = Arc::new(FixedClock::new(
        Utc.with_ymd_and_hms(2026, 11, 23, 12, 0, 0).unwrap(),
    ));
    let clock_dyn = Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>;
    let jwt = AuthJwtState::new(
        Arc::new(Ed25519JwtCodec::from_seed([8_u8; 32], "iss", "aud")),
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock_dyn),
    );
    let hook = Arc::new(RecordingSfuKickHook::default());
    let conversations = ConversationsState {
        repo: Arc::clone(&repo) as Arc<_>,
        rate_limiter: Arc::new(RateLimitState::new()),
        broker: Arc::clone(&broker) as Arc<_>,
        clock: Arc::clone(&clock_dyn),
        sfu_kick_hook: Some(Arc::clone(&hook) as Arc<dyn super::ConversationSfuKickHook>),
    };
    let app = router().with_state(TestState {
        conversations,
        jwt: jwt.clone(),
    });
    let (owner, member, outsider) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let conv_id = repo
        .create_group(owner, "SFU Group", &[member], clock.now_utc())
        .await?
        .conversation
        .id;

    let outsider_tok = issue_token(&jwt, &clock, outsider)?;
    assert_eq!(
        send_delete_member(&app, conv_id, member, &outsider_tok)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(hook.calls.lock().await.is_empty());

    let owner_tok = issue_token(&jwt, &clock, owner)?;
    let started = std::time::Instant::now();
    let ok = send_delete_member(&app, conv_id, member, &owner_tok).await;
    assert_eq!(ok.status(), StatusCode::NO_CONTENT);
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert_eq!(*hook.calls.lock().await, vec![(conv_id, member)]);
    Ok(())
}

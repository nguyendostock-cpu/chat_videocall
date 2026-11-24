//! Shared harness, request builders, and SFU kick hook mock for `modules::conversations` unit tests.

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
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
use chat_sync_engine::broker::InProcessBroker;

use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

use super::super::{
    ConversationSfuKickHook, ConversationsState, InMemoryConversationsRepository, router,
};

pub(super) type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone)]
pub(super) struct TestState {
    pub(super) conversations: ConversationsState,
    pub(super) jwt: AuthJwtState,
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

pub(super) struct Harness {
    pub(super) app: Router,
    pub(super) jwt: AuthJwtState,
    pub(super) clock: Arc<FixedClock>,
    pub(super) repo: Arc<InMemoryConversationsRepository>,
    pub(super) broker: Arc<InProcessBroker>,
}

pub(super) fn build_harness() -> Result<Harness, String> {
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
        detail_coalescer: Arc::new(chat_sync_engine::coalescer::SingleflightCoalescer::default()),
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

pub(super) fn issue_token(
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

pub(super) async fn send_json(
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

pub(super) async fn setup_test_group(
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

pub(super) fn find_member_role(json: &Value, user_id: Uuid) -> Option<&str> {
    json["members"]
        .as_array()?
        .iter()
        .find(|m| m["user_id"] == user_id.to_string())
        .and_then(|m| m["role"].as_str())
}

#[derive(Debug, Default)]
pub(super) struct RecordingSfuKickHook {
    pub(super) calls: tokio::sync::Mutex<Vec<(Uuid, Uuid)>>,
}

#[async_trait::async_trait]
impl ConversationSfuKickHook for RecordingSfuKickHook {
    async fn kick_participant_from_conversation(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<usize, chat_common::error::AppError> {
        self.calls.lock().await.push((conversation_id, user_id));
        Ok(1)
    }
}

pub(super) async fn send_delete_member(
    app: &Router,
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

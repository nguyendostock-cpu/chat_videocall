use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Request, StatusCode, header};
use chrono::{DateTime, TimeZone, Utc};
use serde_json::Value;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::error::AppError;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};

use super::{
    UserProfileDto, UserSearchItemDto, UsersRepository, UsersState, build_like_search_pattern,
    router,
};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

#[derive(Debug)]
struct MockUsersRepo {
    users: Vec<UserProfileDto>,
    blocked_pairs: HashSet<(Uuid, Uuid)>,
}

#[async_trait]
impl UsersRepository for MockUsersRepo {
    async fn get_me(&self, user_id: Uuid) -> Result<Option<UserProfileDto>, AppError> {
        Ok(self.users.iter().find(|u| u.id == user_id).cloned())
    }

    async fn update_me(
        &self,
        user_id: Uuid,
        display_name: Option<&str>,
        avatar_media_id: Option<Uuid>,
    ) -> Result<Option<UserProfileDto>, AppError> {
        let mut found = self.users.iter().find(|u| u.id == user_id).cloned();
        if let Some(ref mut user) = found {
            if let Some(name) = display_name {
                user.display_name = name.to_owned();
            }
            if let Some(avatar) = avatar_media_id {
                user.avatar_media_id = Some(avatar);
            }
        }
        Ok(found)
    }

    async fn search_users(
        &self,
        searcher_id: Uuid,
        escaped_like_pattern: &str,
        limit: i64,
    ) -> Result<Vec<UserSearchItemDto>, AppError> {
        let needle = escaped_like_pattern.trim_matches('%').replace('\\', "");
        let max_items = usize::try_from(limit).unwrap_or(20);
        Ok(self
            .users
            .iter()
            .filter(|u| u.id != searcher_id)
            .filter(|u| {
                !self.blocked_pairs.contains(&(u.id, searcher_id))
                    && !self.blocked_pairs.contains(&(searcher_id, u.id))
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
}

#[derive(Clone)]
struct TestState {
    users: UsersState,
    jwt: AuthJwtState,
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

fn build_search_harness() -> (Router, String) {
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let clock = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [21_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    );
    let (alice, bob, blocker) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let mut blocked_pairs = HashSet::new();
    blocked_pairs.insert((blocker, alice));

    let repo = Arc::new(MockUsersRepo {
        users: vec![
            make_user(alice, "alice", "alice@example.com", "Alice", start),
            make_user(bob, "bob_dev", "bob@example.com", "Bob", start),
            make_user(
                blocker,
                "bob_blocker",
                "blocker@example.com",
                "Blocker",
                start,
            ),
        ],
        blocked_pairs,
    });
    let app: Router = router().with_state(TestState {
        users: UsersState {
            repo,
            rate_limiter: Arc::new(RateLimitState::new()),
        },
        jwt: jwt.clone(),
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

#[test]
fn like_pattern_escapes_sql_wildcards() {
    // Arrange & Act
    let pattern = build_like_search_pattern("Alice_100%\\x");

    // Assert
    assert_eq!(pattern, "%alice\\_100\\%\\\\x%");
}

#[tokio::test]
async fn search_users_hides_blocked_users_and_omits_emails() {
    // Arrange
    let (app, token) = build_search_harness();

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

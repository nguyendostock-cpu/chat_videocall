//! User profile (`GET`/`PATCH /api/v1/users/me`) & block-aware username search (`GET /api/v1/users/search`) (`WP-02`, `US-005`).

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::{FromRef, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use chat_common::error::AppError;

use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};

/// Full authenticated user profile (`GET/PATCH /api/v1/users/me`).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct UserProfileDto {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub display_name: String,
    pub avatar_media_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// Public search result item (`GET /api/v1/users/search`) — intentionally omits email (Zero-PII).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct UserSearchItemDto {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub avatar_media_id: Option<Uuid>,
}

/// Response payload for `GET /api/v1/users/search`.
#[derive(Debug, Clone, Serialize)]
pub struct SearchUsersResponse {
    pub users: Vec<UserSearchItemDto>,
}

/// Request payload for `PATCH /api/v1/users/me`.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: Option<String>,
    pub avatar_media_id: Option<Uuid>,
}

/// Query parameters for `GET /api/v1/users/search`.
#[derive(Debug, Clone, Deserialize)]
pub struct SearchUsersQuery {
    pub username: String,
    pub limit: Option<u32>,
}

/// Storage abstraction for user profile and search queries.
#[async_trait]
pub trait UsersRepository: Send + Sync + fmt::Debug {
    /// Fetches the profile of an active (non-deleted) user.
    async fn get_me(&self, user_id: Uuid) -> Result<Option<UserProfileDto>, AppError>;

    /// Updates `display_name` and/or `avatar_media_id` for `user_id`.
    async fn update_me(
        &self,
        user_id: Uuid,
        display_name: Option<&str>,
        avatar_media_id: Option<Uuid>,
    ) -> Result<Option<UserProfileDto>, AppError>;

    /// Searches active users by username prefix/substring while hiding blocked relationships.
    async fn search_users(
        &self,
        searcher_id: Uuid,
        escaped_like_pattern: &str,
        limit: i64,
    ) -> Result<Vec<UserSearchItemDto>, AppError>;
}

/// PostgreSQL-backed [`UsersRepository`].
#[derive(Debug, Clone)]
pub struct PgUsersRepository {
    pool: PgPool,
}

impl PgUsersRepository {
    /// Creates a new `PostgreSQL` users repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl UsersRepository for PgUsersRepository {
    async fn get_me(&self, user_id: Uuid) -> Result<Option<UserProfileDto>, AppError> {
        sqlx::query_as::<_, UserProfileDto>(
            "SELECT id, username, email, display_name, avatar_media_id, created_at
             FROM users
             WHERE id = $1 AND status <> 'DELETED'",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn update_me(
        &self,
        user_id: Uuid,
        display_name: Option<&str>,
        avatar_media_id: Option<Uuid>,
    ) -> Result<Option<UserProfileDto>, AppError> {
        if let Some(media_id) = avatar_media_id {
            let owned_avatar: Option<(Uuid,)> = sqlx::query_as(
                "SELECT id
                 FROM media_objects
                 WHERE id = $1
                   AND uploader_id = $2
                   AND usage_scope = 'AVATAR'
                   AND status = 'READY'",
            )
            .bind(media_id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

            if owned_avatar.is_none() {
                return Err(AppError::InvalidInput {
                    message: "avatar_media_id must reference a READY AVATAR uploaded by you"
                        .to_owned(),
                });
            }
        }

        sqlx::query_as::<_, UserProfileDto>(
            "UPDATE users
             SET display_name = COALESCE($2, display_name),
                 avatar_media_id = COALESCE($3, avatar_media_id),
                 updated_at = NOW()
             WHERE id = $1 AND status <> 'DELETED'
             RETURNING id, username, email, display_name, avatar_media_id, created_at",
        )
        .bind(user_id)
        .bind(display_name)
        .bind(avatar_media_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn search_users(
        &self,
        searcher_id: Uuid,
        escaped_like_pattern: &str,
        limit: i64,
    ) -> Result<Vec<UserSearchItemDto>, AppError> {
        sqlx::query_as::<_, UserSearchItemDto>(
            "SELECT u.id, u.username, u.display_name, u.avatar_media_id
             FROM users u
             WHERE u.status = 'ACTIVE'
               AND u.id <> $1
               AND LOWER(u.username) LIKE $2 ESCAPE '\\'
               AND NOT EXISTS (
                   SELECT 1
                   FROM user_blocks b
                   WHERE (b.blocker_id = u.id AND b.blocked_id = $1)
                      OR (b.blocker_id = $1 AND b.blocked_id = u.id)
               )
             ORDER BY u.username ASC
             LIMIT $3",
        )
        .bind(searcher_id)
        .bind(escaped_like_pattern)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
    }
}

/// Shared state for `/api/v1/users/*` routes owned by `WP-02`.
#[derive(Debug, Clone)]
pub struct UsersState {
    pub repo: Arc<dyn UsersRepository>,
    pub rate_limiter: Arc<RateLimitState>,
}

impl UsersState {
    /// Creates production [`UsersState`] backed by `PostgreSQL`.
    #[must_use]
    pub fn from_pg(pool: PgPool, rate_limiter: Arc<RateLimitState>) -> Self {
        Self {
            repo: Arc::new(PgUsersRepository::new(pool)),
            rate_limiter,
        }
    }
}

/// Escapes SQL `LIKE` wildcard characters (`\`, `%`, `_`) and wraps as a case-folded substring pattern.
#[must_use]
pub fn build_like_search_pattern(raw_query: &str) -> String {
    let lower = raw_query.trim().to_ascii_lowercase();
    let mut escaped = String::with_capacity(lower.len().saturating_add(4));
    for ch in lower.chars() {
        match ch {
            '\\' | '%' | '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            other => escaped.push(other),
        }
    }
    format!("%{escaped}%")
}

/// `GET /api/v1/users/me`
pub async fn get_me(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let profile = state
        .repo
        .get_me(principal.user_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0))?;

    Ok((StatusCode::OK, Json(profile)))
}

/// `PATCH /api/v1/users/me`
pub async fn update_me(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Json(body): Json<UpdateProfileRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let cleaned_name = match body.display_name {
        Some(raw) => {
            let trimmed = raw.trim().to_owned();
            if trimmed.is_empty() || trimmed.chars().count() > 64 {
                return Err(HttpError::with_request_id(
                    AppError::InvalidInput {
                        message: "display_name must be 1..=64 characters".to_owned(),
                    },
                    req_id.0,
                ));
            }
            Some(trimmed)
        }
        None => None,
    };

    if cleaned_name.is_none() && body.avatar_media_id.is_none() {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "at least one profile field must be provided".to_owned(),
            },
            req_id.0,
        ));
    }

    let updated = state
        .repo
        .update_me(
            principal.user_id,
            cleaned_name.as_deref(),
            body.avatar_media_id,
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0))?;

    Ok((StatusCode::OK, Json(updated)))
}

/// `GET /api/v1/users/search?username=<q>&limit=20`
pub async fn search_users(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Query(query): Query<SearchUsersQuery>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::UserSearchUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let trimmed = query.username.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "username search query must be 1..=32 characters".to_owned(),
            },
            req_id.0,
        ));
    }

    let limit = i64::from(query.limit.unwrap_or(20).clamp(1, 50));
    let pattern = build_like_search_pattern(trimmed);
    let users = state
        .repo
        .search_users(principal.user_id, &pattern, limit)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((StatusCode::OK, Json(SearchUsersResponse { users })))
}

/// Mounts `/api/v1/users/me` and `/api/v1/users/search`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    UsersState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new()
        .route("/api/v1/users/me", get(get_me).patch(update_me))
        .route("/api/v1/users/search", get(search_users))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use async_trait::async_trait;
    use axum::Router;
    use axum::body::Body;
    use axum::extract::FromRef;
    use axum::http::{Request, StatusCode, header};
    use chrono::{TimeZone, Utc};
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

        let alice = Uuid::now_v7();
        let bob = Uuid::now_v7();
        let blocker = Uuid::now_v7();

        let mut blocked_pairs = HashSet::new();
        blocked_pairs.insert((blocker, alice));

        let repo = Arc::new(MockUsersRepo {
            users: vec![
                UserProfileDto {
                    id: alice,
                    username: "alice".to_owned(),
                    email: "alice@example.com".to_owned(),
                    display_name: "Alice".to_owned(),
                    avatar_media_id: None,
                    created_at: start,
                },
                UserProfileDto {
                    id: bob,
                    username: "bob_dev".to_owned(),
                    email: "bob@example.com".to_owned(),
                    display_name: "Bob".to_owned(),
                    avatar_media_id: None,
                    created_at: start,
                },
                UserProfileDto {
                    id: blocker,
                    username: "bob_blocker".to_owned(),
                    email: "blocker@example.com".to_owned(),
                    display_name: "Blocker".to_owned(),
                    avatar_media_id: None,
                    created_at: start,
                },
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
            .unwrap();

        // Act
        let req = Request::builder()
            .uri("/api/v1/users/search?username=bob")
            .header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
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
}

//! `PostgreSQL` persistence repository for `/api/v1/users/*` (`US-005`).

use std::fmt;

use async_trait::async_trait;
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;

use super::types::{UserProfileDto, UserSearchItemDto};

const SQL_GET_USER_PROFILE: &str = "\
SELECT id, username, email, display_name, avatar_media_id, created_at
FROM users
WHERE id = $1 AND status <> 'DELETED'";

const SQL_VERIFY_OWNED_AVATAR: &str = "\
SELECT id
FROM media_objects
WHERE id = $1
  AND uploader_id = $2
  AND usage_scope = 'AVATAR'
  AND status = 'READY'";

const SQL_UPDATE_USER_PROFILE: &str = "\
UPDATE users
SET display_name = COALESCE($2, display_name),
    avatar_media_id = COALESCE($3, avatar_media_id),
    updated_at = NOW()
WHERE id = $1 AND status <> 'DELETED'
RETURNING id, username, email, display_name, avatar_media_id, created_at";

const SQL_SEARCH_USERS_BLOCK_AWARE: &str = "\
SELECT u.id, u.username, u.display_name, u.avatar_media_id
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
LIMIT $3";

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
        sqlx::query_as::<_, UserProfileDto>(SQL_GET_USER_PROFILE)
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
            let owned_avatar: Option<(Uuid,)> = sqlx::query_as(SQL_VERIFY_OWNED_AVATAR)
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

        sqlx::query_as::<_, UserProfileDto>(SQL_UPDATE_USER_PROFILE)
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
        sqlx::query_as::<_, UserSearchItemDto>(SQL_SEARCH_USERS_BLOCK_AWARE)
            .bind(searcher_id)
            .bind(escaped_like_pattern)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }
}

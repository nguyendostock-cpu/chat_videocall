//! `PostgreSQL` persistence repository for `/api/v1/users/*` (`US-005`, `US-006`).

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::types::{
    DeleteAccountOutcome, DeleteAccountParams, RevokedUserDevice, UserProfileDto, UserSearchItemDto,
};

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

const SQL_GET_PASSWORD_HASH_FOR_DELETE: &str = "\
SELECT password_hash
FROM users
WHERE id = $1 AND status <> 'DELETED'";

const SQL_LOCK_USER_FOR_DELETE: &str = "\
SELECT status
FROM users
WHERE id = $1 AND status <> 'DELETED'
FOR UPDATE";

const SQL_LIST_OWNED_GROUPS: &str = "\
SELECT cm.conversation_id
FROM conversation_members cm
INNER JOIN conversations c ON c.id = cm.conversation_id
WHERE cm.user_id = $1
  AND cm.role = 'OWNER'
  AND c.conv_type = 'GROUP'
ORDER BY cm.conversation_id ASC
FOR UPDATE OF cm";

const SQL_FIND_GROUP_SUCCESSOR: &str = "\
SELECT user_id
FROM conversation_members
WHERE conversation_id = $1 AND user_id <> $2
ORDER BY CASE role WHEN 'ADMIN' THEN 0 ELSE 1 END ASC,
         joined_at ASC,
         user_id ASC
LIMIT 1";

const SQL_PROMOTE_GROUP_OWNER: &str = "\
UPDATE conversation_members
SET role = 'OWNER'
WHERE conversation_id = $1 AND user_id = $2";

const SQL_DELETE_USER_MEMBERSHIPS: &str = "\
DELETE FROM conversation_members
WHERE user_id = $1";

const SQL_REVOKE_ALL_DEVICES_AND_CLEAR_PUSH: &str = "\
UPDATE user_devices
SET revoked_at = COALESCE(revoked_at, $2),
    refresh_token_hash = NULL,
    push_token = NULL,
    voip_push_token = NULL,
    session_ver = session_ver + 1
WHERE user_id = $1
RETURNING id, session_ver - 1";

const SQL_INSERT_REVOKED_DEVICE_EVENT: &str = "\
INSERT INTO revoked_device_events (
    device_id, user_id, revoked_session_ver, reason, revoked_at, expires_at
) VALUES ($1, $2, $3, 'ACCOUNT_DELETED', $4, $5)";

const SQL_DELETE_USER_BLOCKS: &str = "\
DELETE FROM user_blocks
WHERE blocker_id = $1 OR blocked_id = $1";

const SQL_DELETE_USER_RESET_TOKENS: &str = "\
DELETE FROM password_reset_tokens
WHERE user_id = $1";

const SQL_ANONYMIZE_DELETED_USER: &str = "\
UPDATE users
SET username = $2,
    email = $3,
    email_verified_at = NULL,
    password_hash = '!DELETED!',
    display_name = 'Deleted User',
    avatar_media_id = NULL,
    status = 'DELETED',
    failed_login_count = 0,
    locked_until = NULL,
    deleted_at = $4,
    updated_at = $4
WHERE id = $1 AND status <> 'DELETED'";

/// Storage abstraction for user profile, search, and account deletion queries.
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

    /// Fetches the stored Argon2id password hash for `user_id` if not deleted.
    async fn get_password_hash(&self, user_id: Uuid) -> Result<Option<String>, AppError>;

    /// Atomically transfers group ownership, deletes memberships, revokes all devices with
    /// `ACCOUNT_DELETED` events, clears push tokens, and anonymizes PII for `user_id`.
    async fn delete_account_and_revoke(
        &self,
        params: DeleteAccountParams,
    ) -> Result<Option<DeleteAccountOutcome>, AppError>;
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
            .map_err(map_sqlx_error)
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
                .map_err(map_sqlx_error)?;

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
            .map_err(map_sqlx_error)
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
            .map_err(map_sqlx_error)
    }

    async fn get_password_hash(&self, user_id: Uuid) -> Result<Option<String>, AppError> {
        let row: Option<(String,)> = sqlx::query_as(SQL_GET_PASSWORD_HASH_FOR_DELETE)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(row.map(|(hash,)| hash))
    }

    async fn delete_account_and_revoke(
        &self,
        params: DeleteAccountParams,
    ) -> Result<Option<DeleteAccountOutcome>, AppError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx_error)?;

        let locked: Option<(String,)> = sqlx::query_as(SQL_LOCK_USER_FOR_DELETE)
            .bind(params.user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx_error)?;
        if locked.is_none() {
            tx.rollback().await.map_err(map_sqlx_error)?;
            return Ok(None);
        }

        let transferred_group_count = transfer_owned_groups_in_tx(&mut tx, params.user_id).await?;
        cleanup_user_relations_in_tx(&mut tx, params.user_id).await?;
        let revoked_devices = revoke_devices_in_tx(&mut tx, params.user_id, params.now).await?;
        anonymize_user_in_tx(&mut tx, &params).await?;

        tx.commit().await.map_err(map_sqlx_error)?;
        Ok(Some(DeleteAccountOutcome {
            revoked_devices,
            transferred_group_count,
        }))
    }
}

async fn transfer_owned_groups_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<usize, AppError> {
    let owned_groups: Vec<(Uuid,)> = sqlx::query_as(SQL_LIST_OWNED_GROUPS)
        .bind(user_id)
        .fetch_all(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    let mut transferred = 0_usize;
    for (conv_id,) in owned_groups {
        let successor: Option<(Uuid,)> = sqlx::query_as(SQL_FIND_GROUP_SUCCESSOR)
            .bind(conv_id)
            .bind(user_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(map_sqlx_error)?;

        if let Some((successor_id,)) = successor {
            sqlx::query(SQL_PROMOTE_GROUP_OWNER)
                .bind(conv_id)
                .bind(successor_id)
                .execute(&mut **tx)
                .await
                .map_err(map_sqlx_error)?;
            transferred = transferred.saturating_add(1);
        }
    }
    Ok(transferred)
}

async fn cleanup_user_relations_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(SQL_DELETE_USER_MEMBERSHIPS)
        .bind(user_id)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;
    sqlx::query(SQL_DELETE_USER_BLOCKS)
        .bind(user_id)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;
    sqlx::query(SQL_DELETE_USER_RESET_TOKENS)
        .bind(user_id)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;
    Ok(())
}

async fn revoke_devices_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    now: DateTime<Utc>,
) -> Result<Vec<RevokedUserDevice>, AppError> {
    let rows: Vec<(Uuid, i32)> = sqlx::query_as(SQL_REVOKE_ALL_DEVICES_AND_CLEAR_PUSH)
        .bind(user_id)
        .bind(now)
        .fetch_all(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    let expires_at = now + ChronoDuration::minutes(15);
    let mut out = Vec::with_capacity(rows.len());
    for (device_id, raw_sver) in rows {
        sqlx::query(SQL_INSERT_REVOKED_DEVICE_EVENT)
            .bind(device_id)
            .bind(user_id)
            .bind(raw_sver)
            .bind(now)
            .bind(expires_at)
            .execute(&mut **tx)
            .await
            .map_err(map_sqlx_error)?;

        out.push(RevokedUserDevice {
            device_id,
            revoked_session_ver: u32::try_from(raw_sver).unwrap_or(1),
        });
    }
    Ok(out)
}

async fn anonymize_user_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    params: &DeleteAccountParams,
) -> Result<(), AppError> {
    sqlx::query(SQL_ANONYMIZE_DELETED_USER)
        .bind(params.user_id)
        .bind(&params.anonymized_username)
        .bind(&params.anonymized_email)
        .bind(params.now)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;
    Ok(())
}

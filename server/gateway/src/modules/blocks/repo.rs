//! `PostgreSQL` & in-memory persistence repositories for `/api/v1/users/blocks` (`G1-D3`).

use std::collections::{HashMap, HashSet};
use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;

use super::types::{BlockedUserDto, InMemoryBlockUser};

/// SQL: Bidirectional block lookup between two users (`user_blocks` PK + `idx_user_blocks_blocked_id`).
pub const SQL_IS_BLOCKED_EITHER_WAY: &str = "\
SELECT 1 \
FROM user_blocks \
WHERE (blocker_id = $1 AND blocked_id = $2) \
   OR (blocker_id = $2 AND blocked_id = $1) \
LIMIT 1";

/// SQL: List all users blocked by `blocker_id`.
pub const SQL_LIST_BLOCKED_USERS: &str = "\
SELECT u.id AS user_id, \
       u.username, \
       u.display_name, \
       b.created_at AS blocked_at \
FROM user_blocks b \
INNER JOIN users u ON u.id = b.blocked_id \
WHERE b.blocker_id = $1 \
  AND u.status <> 'DELETED' \
ORDER BY b.created_at DESC, u.id ASC";

/// SQL: Verify target user exists and is not deleted before inserting into `user_blocks`.
pub const SQL_CHECK_ACTIVE_TARGET_USER: &str = "\
SELECT 1 \
FROM users \
WHERE id = $1 AND status <> 'DELETED'";

/// SQL: Idempotent insert into `user_blocks` returning `created_at`.
pub const SQL_UPSERT_USER_BLOCK: &str = "\
INSERT INTO user_blocks (blocker_id, blocked_id, created_at) \
VALUES ($1, $2, $3) \
ON CONFLICT (blocker_id, blocked_id) \
DO UPDATE SET blocker_id = EXCLUDED.blocker_id \
RETURNING created_at";

/// SQL: Delete block relation `(blocker_id, blocked_id)`.
pub const SQL_DELETE_USER_BLOCK: &str = "\
DELETE FROM user_blocks \
WHERE blocker_id = $1 AND blocked_id = $2";

/// Bidirectional block verification contract used by 1-1 conversations & direct messaging (`G1-D3`).
#[async_trait]
pub trait UserBlockChecker: Send + Sync + fmt::Debug {
    /// Returns `true` if `user_a` blocked `user_b` OR `user_b` blocked `user_a`.
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError>;

    /// Rejects with `403 FORBIDDEN` when a block exists in either direction.
    async fn ensure_not_blocked_either_way(
        &self,
        user_a: Uuid,
        user_b: Uuid,
    ) -> Result<(), AppError> {
        if self.is_blocked_either_way(user_a, user_b).await? {
            return Err(AppError::Forbidden);
        }
        Ok(())
    }
}

/// Persistence boundary for `/api/v1/users/blocks`.
#[async_trait]
pub trait BlocksRepository: UserBlockChecker {
    /// Lists all users blocked by `blocker_id`.
    async fn list_blocks(&self, blocker_id: Uuid) -> Result<Vec<BlockedUserDto>, AppError>;

    /// Persists a block `(blocker_id, blocked_id)` idempotently after validating target existence.
    async fn block_user(
        &self,
        blocker_id: Uuid,
        blocked_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<DateTime<Utc>, AppError>;

    /// Removes a block `(blocker_id, blocked_id)` idempotently. Returns `true` if a row existed.
    async fn unblock_user(&self, blocker_id: Uuid, blocked_id: Uuid) -> Result<bool, AppError>;
}

/// Direct `PostgreSQL` helper checking whether two users have a bidirectional block (`G1-D3`).
pub async fn is_blocked_between_pg(
    pool: &PgPool,
    user_a: Uuid,
    user_b: Uuid,
) -> Result<bool, AppError> {
    if user_a == user_b {
        return Ok(false);
    }
    let row: Option<(i32,)> = sqlx::query_as(SQL_IS_BLOCKED_EITHER_WAY)
        .bind(user_a)
        .bind(user_b)
        .fetch_optional(pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(row.is_some())
}

/// Transactional `PostgreSQL` helper checking bidirectional block inside an open transaction.
pub async fn is_blocked_between_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_a: Uuid,
    user_b: Uuid,
) -> Result<bool, AppError> {
    if user_a == user_b {
        return Ok(false);
    }
    let row: Option<(i32,)> = sqlx::query_as(SQL_IS_BLOCKED_EITHER_WAY)
        .bind(user_a)
        .bind(user_b)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(row.is_some())
}

/// Enforces bidirectional `user_blocks` guard for 1-1 direct message sending (`G1-D3`).
pub async fn assert_direct_message_allowed(
    checker: &dyn UserBlockChecker,
    sender_id: Uuid,
    peer_id: Uuid,
) -> Result<(), AppError> {
    checker
        .ensure_not_blocked_either_way(sender_id, peer_id)
        .await
}

/// `PostgreSQL` 18 implementation of [`BlocksRepository`] and [`UserBlockChecker`].
#[derive(Debug, Clone)]
pub struct PgBlocksRepository {
    pool: PgPool,
}

impl PgBlocksRepository {
    /// Creates a new `PostgreSQL` blocks repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl UserBlockChecker for PgBlocksRepository {
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError> {
        is_blocked_between_pg(&self.pool, user_a, user_b).await
    }
}

#[async_trait]
impl BlocksRepository for PgBlocksRepository {
    async fn list_blocks(&self, blocker_id: Uuid) -> Result<Vec<BlockedUserDto>, AppError> {
        sqlx::query_as::<_, BlockedUserDto>(SQL_LIST_BLOCKED_USERS)
            .bind(blocker_id)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn block_user(
        &self,
        blocker_id: Uuid,
        target_user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<DateTime<Utc>, AppError> {
        if blocker_id == target_user_id {
            return Err(AppError::InvalidInput {
                message: "Cannot block yourself".to_owned(),
            });
        }
        let target_exists: Option<(i32,)> = sqlx::query_as(SQL_CHECK_ACTIVE_TARGET_USER)
            .bind(target_user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        if target_exists.is_none() {
            return Err(AppError::NotFound);
        }
        let (blocked_at,): (DateTime<Utc>,) = sqlx::query_as(SQL_UPSERT_USER_BLOCK)
            .bind(blocker_id)
            .bind(target_user_id)
            .bind(now)
            .fetch_one(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(blocked_at)
    }

    async fn unblock_user(&self, blocker_id: Uuid, target_user_id: Uuid) -> Result<bool, AppError> {
        if blocker_id == target_user_id {
            return Err(AppError::InvalidInput {
                message: "Cannot unblock yourself".to_owned(),
            });
        }
        let res = sqlx::query(SQL_DELETE_USER_BLOCK)
            .bind(blocker_id)
            .bind(target_user_id)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(res.rows_affected() > 0)
    }
}

#[derive(Debug, Default)]
struct InMemoryBlocksInner {
    users: HashMap<Uuid, InMemoryBlockUser>,
    blocks: HashMap<(Uuid, Uuid), DateTime<Utc>>,
    deleted_users: HashSet<Uuid>,
}

/// Deterministic in-memory implementation of [`BlocksRepository`] and [`UserBlockChecker`].
#[derive(Debug, Default)]
pub struct InMemoryBlocksRepository {
    inner: Mutex<InMemoryBlocksInner>,
}

impl InMemoryBlocksRepository {
    /// Creates an empty in-memory blocks repository.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an active user for unit tests.
    pub async fn register_user(&self, id: Uuid, username: &str, display_name: &str) {
        let mut guard = self.inner.lock().await;
        guard.deleted_users.remove(&id);
        guard.users.insert(
            id,
            InMemoryBlockUser {
                id,
                username: username.to_owned(),
                display_name: display_name.to_owned(),
            },
        );
    }
}

#[async_trait]
impl UserBlockChecker for InMemoryBlocksRepository {
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError> {
        if user_a == user_b {
            return Ok(false);
        }
        let guard = self.inner.lock().await;
        Ok(guard.blocks.contains_key(&(user_a, user_b))
            || guard.blocks.contains_key(&(user_b, user_a)))
    }
}

#[async_trait]
impl BlocksRepository for InMemoryBlocksRepository {
    async fn list_blocks(&self, blocker_id: Uuid) -> Result<Vec<BlockedUserDto>, AppError> {
        let guard = self.inner.lock().await;
        let mut out: Vec<BlockedUserDto> = guard
            .blocks
            .iter()
            .filter(|((blocker, blocked), _)| {
                *blocker == blocker_id && !guard.deleted_users.contains(blocked)
            })
            .filter_map(|((_, blocked), blocked_at)| {
                guard.users.get(blocked).map(|user| BlockedUserDto {
                    user_id: user.id,
                    username: user.username.clone(),
                    display_name: user.display_name.clone(),
                    blocked_at: *blocked_at,
                })
            })
            .collect();
        out.sort_by(|a, b| {
            b.blocked_at
                .cmp(&a.blocked_at)
                .then_with(|| a.user_id.cmp(&b.user_id))
        });
        Ok(out)
    }

    async fn block_user(
        &self,
        blocker_id: Uuid,
        target_user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<DateTime<Utc>, AppError> {
        if blocker_id == target_user_id {
            return Err(AppError::InvalidInput {
                message: "Cannot block yourself".to_owned(),
            });
        }
        let mut guard = self.inner.lock().await;
        if !guard.users.contains_key(&target_user_id)
            || guard.deleted_users.contains(&target_user_id)
        {
            return Err(AppError::NotFound);
        }
        let blocked_at = *guard
            .blocks
            .entry((blocker_id, target_user_id))
            .or_insert(now);
        Ok(blocked_at)
    }

    async fn unblock_user(&self, blocker_id: Uuid, target_user_id: Uuid) -> Result<bool, AppError> {
        if blocker_id == target_user_id {
            return Err(AppError::InvalidInput {
                message: "Cannot unblock yourself".to_owned(),
            });
        }
        let mut guard = self.inner.lock().await;
        Ok(guard.blocks.remove(&(blocker_id, target_user_id)).is_some())
    }
}

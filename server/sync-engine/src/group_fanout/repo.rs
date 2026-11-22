//! `PostgreSQL` and in-memory persistence adapters for [`super::GroupFanoutService`].

use std::collections::HashMap;
use std::fmt;

use async_trait::async_trait;
use sqlx::{FromRow, PgPool};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;

use super::domain::should_advance_read_cursor;
use crate::watermark::compute_unread_count;

/// SQL: Fetch all member IDs of a conversation in deterministic ascending order.
pub const SQL_FETCH_CONVERSATION_MEMBER_IDS: &str = "\
SELECT user_id \
FROM conversation_members \
WHERE conversation_id = $1 \
ORDER BY user_id ASC";

/// SQL: Forward-only update of the sender's read cursor so self multi-device echo never bumps `unread_count`.
pub const SQL_ADVANCE_SENDER_READ_CURSOR: &str = "\
UPDATE conversation_members \
SET last_read_epoch = $3, last_read_seq_id = $4 \
WHERE conversation_id = $1 \
  AND user_id = $2 \
  AND ( \
      last_read_epoch < $3 \
      OR (last_read_epoch = $3 AND last_read_seq_id < $4) \
  )";

/// Persistence boundary for [`super::GroupFanoutService`].
#[async_trait]
pub trait GroupFanoutStore: Send + Sync + fmt::Debug {
    /// Lists all current members of `conversation_id`.
    async fn fetch_member_ids(&self, conversation_id: Uuid) -> Result<Vec<Uuid>, AppError>;

    /// Advances the sender's own `last_read_epoch` / `last_read_seq_id` forward-only so self
    /// multi-device echo never increments `unread_count` for the sender.
    async fn advance_sender_read_cursor(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Result<(), AppError>;
}

#[derive(Debug, FromRow)]
struct MemberIdRow {
    user_id: Uuid,
}

/// `PostgreSQL` 18 implementation of [`GroupFanoutStore`].
#[derive(Debug, Clone)]
pub struct PgGroupFanoutStore {
    pool: PgPool,
}

impl PgGroupFanoutStore {
    /// Creates a `PostgreSQL` group fanout store backed by `pool`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl GroupFanoutStore for PgGroupFanoutStore {
    async fn fetch_member_ids(&self, conversation_id: Uuid) -> Result<Vec<Uuid>, AppError> {
        let rows = sqlx::query_as::<_, MemberIdRow>(SQL_FETCH_CONVERSATION_MEMBER_IDS)
            .bind(conversation_id)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(rows.into_iter().map(|row| row.user_id).collect())
    }

    async fn advance_sender_read_cursor(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Result<(), AppError> {
        let epoch_i32 = i32::try_from(timeline_epoch).map_err(|_| AppError::InvalidInput {
            message: "timeline_epoch overflow".to_owned(),
        })?;
        let seq_i64 = i64::try_from(seq_id).map_err(|_| AppError::InvalidInput {
            message: "seq_id overflow".to_owned(),
        })?;

        sqlx::query(SQL_ADVANCE_SENDER_READ_CURSOR)
            .bind(conversation_id)
            .bind(sender_id)
            .bind(epoch_i32)
            .bind(seq_i64)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(())
    }
}

/// In-memory member state tracked by [`InMemoryGroupFanoutStore`] for deterministic unit tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InMemoryMemberCursor {
    pub last_read_epoch: u32,
    pub last_read_seq_id: u64,
}

/// Deterministic in-memory implementation of [`GroupFanoutStore`] for unit tests.
#[derive(Debug, Default)]
pub struct InMemoryGroupFanoutStore {
    members: Mutex<HashMap<Uuid, HashMap<Uuid, InMemoryMemberCursor>>>,
}

impl InMemoryGroupFanoutStore {
    /// Creates an empty in-memory fanout store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `user_id` to `conversation_id` with initial read cursor `(last_read_epoch, last_read_seq_id)`.
    pub async fn add_member(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
        last_read_epoch: u32,
        last_read_seq_id: u64,
    ) {
        let mut guard = self.members.lock().await;
        guard.entry(conversation_id).or_default().insert(
            user_id,
            InMemoryMemberCursor {
                last_read_epoch,
                last_read_seq_id,
            },
        );
    }

    /// Computes a member's current `unread_count` against `(server_epoch, server_head_seq)`.
    pub async fn unread_count_for(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
        server_epoch: u32,
        server_head_seq: u64,
    ) -> Option<u32> {
        let guard = self.members.lock().await;
        let cursor = guard.get(&conversation_id)?.get(&user_id)?;
        Some(compute_unread_count(
            server_epoch,
            server_head_seq,
            cursor.last_read_epoch,
            cursor.last_read_seq_id,
        ))
    }
}

#[async_trait]
impl GroupFanoutStore for InMemoryGroupFanoutStore {
    async fn fetch_member_ids(&self, conversation_id: Uuid) -> Result<Vec<Uuid>, AppError> {
        let guard = self.members.lock().await;
        let mut ids: Vec<Uuid> = guard
            .get(&conversation_id)
            .map(|room| room.keys().copied().collect())
            .unwrap_or_default();
        ids.sort_unstable();
        Ok(ids)
    }

    async fn advance_sender_read_cursor(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Result<(), AppError> {
        let mut guard = self.members.lock().await;
        if let Some(cursor) = guard
            .get_mut(&conversation_id)
            .and_then(|room| room.get_mut(&sender_id))
            && should_advance_read_cursor(
                cursor.last_read_epoch,
                cursor.last_read_seq_id,
                timeline_epoch,
                seq_id,
            )
        {
            cursor.last_read_epoch = timeline_epoch;
            cursor.last_read_seq_id = seq_id;
        }
        Ok(())
    }
}

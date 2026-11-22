//! `PostgreSQL` 18 [`WatermarkStore`] adapter isolating all `sqlx::query*` calls.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;

use super::{
    SQL_CHECK_MEMBERSHIP, SQL_FETCH_DELTA_RANGE, SQL_FETCH_EDITED_MESSAGES_SINCE,
    SQL_FETCH_INLINE_MESSAGES_LATERAL, SQL_FETCH_TOMBSTONES_SINCE, SQL_FETCH_USER_CONVERSATIONS,
    SQL_UPDATE_MEMBER_READ_CURSOR, WatermarkStore,
};
use crate::watermark::types::{
    LateralInlineTarget, MAX_EDITED_MESSAGES_PER_SYNC, MAX_INLINE_HOT_ROOMS,
    MAX_TOMBSTONES_PER_SYNC, NormalizedReadCursor, StoredMessageRow, StoredTombstoneRow,
    UserConversationState,
};

/// `PostgreSQL` 18 implementation of [`WatermarkStore`] using parameterized `sqlx` queries.
#[derive(Debug, Clone)]
pub struct PgWatermarkStore {
    pool: PgPool,
}

impl PgWatermarkStore {
    /// Creates a `PostgreSQL` watermark store backed by `pool`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl WatermarkStore for PgWatermarkStore {
    async fn fetch_user_conversations(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<UserConversationState>, AppError> {
        sqlx::query_as::<_, UserConversationState>(SQL_FETCH_USER_CONVERSATIONS)
            .bind(user_id)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn fetch_inline_messages_lateral(
        &self,
        targets: &[LateralInlineTarget],
        per_room_limit: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        if targets.is_empty() || per_room_limit == 0 {
            return Ok(Vec::new());
        }
        let cap_len = targets.len().min(MAX_INLINE_HOT_ROOMS);
        let mut conv_ids = Vec::with_capacity(cap_len);
        let mut epochs = Vec::with_capacity(cap_len);
        let mut last_seqs = Vec::with_capacity(cap_len);
        for target in targets.iter().take(MAX_INLINE_HOT_ROOMS) {
            conv_ids.push(target.conversation_id);
            epochs.push(to_i32(target.timeline_epoch, "timeline_epoch")?);
            last_seqs.push(to_i64(target.local_last_seq, "local_last_seq")?);
        }

        sqlx::query_as::<_, StoredMessageRow>(SQL_FETCH_INLINE_MESSAGES_LATERAL)
            .bind(&conv_ids)
            .bind(&epochs)
            .bind(&last_seqs)
            .bind(i64::from(per_room_limit))
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn fetch_tombstones_since(
        &self,
        conversation_ids: &[Uuid],
        last_tombstone_id: u64,
    ) -> Result<Vec<StoredTombstoneRow>, AppError> {
        if conversation_ids.is_empty() {
            return Ok(Vec::new());
        }
        let cursor_i64 = i64::try_from(last_tombstone_id).unwrap_or(i64::MAX);
        sqlx::query_as::<_, StoredTombstoneRow>(SQL_FETCH_TOMBSTONES_SINCE)
            .bind(conversation_ids)
            .bind(cursor_i64)
            .bind(MAX_TOMBSTONES_PER_SYNC)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn fetch_edited_messages_since(
        &self,
        conversation_ids: &[Uuid],
        since_utc: DateTime<Utc>,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        if conversation_ids.is_empty() {
            return Ok(Vec::new());
        }
        sqlx::query_as::<_, StoredMessageRow>(SQL_FETCH_EDITED_MESSAGES_SINCE)
            .bind(conversation_ids)
            .bind(since_utc)
            .bind(MAX_EDITED_MESSAGES_PER_SYNC)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn apply_sorted_read_acks(
        &self,
        user_id: Uuid,
        sorted_cursors: &[NormalizedReadCursor],
    ) -> Result<u64, AppError> {
        if sorted_cursors.is_empty() {
            return Ok(0);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        let mut updated_total: u64 = 0;

        for cursor in sorted_cursors {
            let epoch_i32 = to_i32(cursor.timeline_epoch, "timeline_epoch")?;
            let seq_i64 = to_i64(cursor.last_read_seq_id, "last_read_seq_id")?;
            let result = sqlx::query(SQL_UPDATE_MEMBER_READ_CURSOR)
                .bind(cursor.conversation_id)
                .bind(user_id)
                .bind(epoch_i32)
                .bind(seq_i64)
                .execute(&mut *tx)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
            updated_total = updated_total.saturating_add(result.rows_affected());
        }

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(updated_total)
    }

    async fn is_conversation_member(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, AppError> {
        let row: Option<(i32,)> = sqlx::query_as(SQL_CHECK_MEMBERSHIP)
            .bind(conversation_id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(row.is_some())
    }

    async fn fetch_delta_range_rows(
        &self,
        conversation_id: Uuid,
        timeline_epoch: u32,
        from_seq_inclusive: u64,
        to_seq_inclusive: u64,
        limit_plus_one: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        let epoch_i32 = to_i32(timeline_epoch, "timeline_epoch")?;
        let from_i64 = to_i64(from_seq_inclusive, "from_seq_inclusive")?;
        let to_i64 = to_i64(to_seq_inclusive, "to_seq_inclusive")?;
        sqlx::query_as::<_, StoredMessageRow>(SQL_FETCH_DELTA_RANGE)
            .bind(conversation_id)
            .bind(epoch_i32)
            .bind(from_i64)
            .bind(to_i64)
            .bind(i64::from(limit_plus_one))
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }
}

fn to_i32(value: u32, field: &str) -> Result<i32, AppError> {
    i32::try_from(value).map_err(|_| AppError::InvalidInput {
        message: format!("{field} overflow"),
    })
}

fn to_i64(value: u64, field: &str) -> Result<i64, AppError> {
    i64::try_from(value).map_err(|_| AppError::InvalidInput {
        message: format!("{field} overflow"),
    })
}

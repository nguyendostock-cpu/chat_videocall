//! `PostgreSQL` 18 persistence adapter for [`super::SeqAllocator`].

mod batch_sql;
mod batch_writer;

use std::fmt;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use tokio::sync::mpsc;
use uuid::Uuid;

use chat_common::error::AppError;

use super::domain::{AllocateMessageInput, AllocatedMessage, compute_next_allocation_coords};
use crate::map_sqlx_error;
use batch_writer::BatchRequest;

/// SQL: Step 1 & Step 3 idempotency lookup (unpartitioned global PK across midnight boundaries).
pub const SQL_LOOKUP_IDEMPOTENCY: &str = "\
SELECT conversation_id, sender_id, client_msg_id, server_msg_id, \
       timeline_epoch, seq_id, msg_created_at \
FROM message_idempotency \
WHERE conversation_id = $1 AND sender_id = $2 AND client_msg_id = $3";

/// SQL: Step 2 per-conversation row lock (`FOR UPDATE`).
pub const SQL_LOCK_CONVERSATION: &str = "\
SELECT head_seq_id, timeline_epoch \
FROM conversations \
WHERE id = $1 \
FOR UPDATE";

/// SQL: Step 4a bump `conversations.head_seq_id` and `last_message_at`.
pub const SQL_UPDATE_CONVERSATION_HEAD: &str = "\
UPDATE conversations \
SET head_seq_id = $2, last_message_at = $3, updated_at = $3 \
WHERE id = $1";

/// SQL: Step 4b persist cross-midnight idempotency guard record.
pub const SQL_INSERT_IDEMPOTENCY: &str = "\
INSERT INTO message_idempotency ( \
    conversation_id, sender_id, client_msg_id, server_msg_id, \
    timeline_epoch, seq_id, msg_created_at, expires_at \
) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)";

/// SQL: Step 4c insert into daily-partitioned `messages` table.
pub const SQL_INSERT_MESSAGE: &str = "\
INSERT INTO messages ( \
    conversation_id, timeline_epoch, seq_id, created_at, \
    server_msg_id, sender_id, client_msg_id, msg_type, \
    body_text, media_id, reply_to_msg_id, metadata_json \
) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12::JSONB)";

/// Existing idempotency record returned from `message_idempotency`.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct IdempotencyRecord {
    pub conversation_id: Uuid,
    pub sender_id: Uuid,
    pub client_msg_id: Uuid,
    pub server_msg_id: Uuid,
    pub timeline_epoch: i32,
    pub seq_id: i64,
    pub msg_created_at: DateTime<Utc>,
}

impl AllocatedMessage {
    /// Builds an [`AllocatedMessage`] from an existing [`IdempotencyRecord`].
    pub fn from_idempotency(record: &IdempotencyRecord) -> Result<Self, AppError> {
        let timeline_epoch = u32::try_from(record.timeline_epoch).map_err(|_| {
            AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
        })?;
        let seq_id = u64::try_from(record.seq_id)
            .map_err(|_| AppError::Internal(Box::new(std::io::Error::other("negative seq_id"))))?;
        Ok(Self {
            conversation_id: record.conversation_id,
            client_msg_id: record.client_msg_id,
            server_msg_id: record.server_msg_id,
            timeline_epoch,
            seq_id,
            created_at: record.msg_created_at,
            is_duplicate: true,
        })
    }
}

/// Persistence boundary for [`super::SeqAllocator`].
///
/// Implemented by [`PgSeqStore`] against `PostgreSQL` 18 and by an in-memory store in unit tests.
/// Implementations MUST perform zero network/HTTP/S3/Push calls inside `allocate_under_lock`.
#[async_trait]
pub trait SeqStore: Send + Sync + fmt::Debug {
    /// Step 1: Lock-free fast-path lookup on `message_idempotency`.
    async fn lookup_idempotency(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        client_msg_id: Uuid,
    ) -> Result<Option<IdempotencyRecord>, AppError>;

    /// Steps 2–4: Acquire `FOR UPDATE` on `conversations`, re-check `message_idempotency`,
    /// increment `head_seq_id`, persist idempotency + partitioned `messages` row, and `COMMIT`.
    async fn allocate_under_lock(
        &self,
        input: &AllocateMessageInput,
        server_msg_id: Uuid,
        now: DateTime<Utc>,
        idempotency_expires_at: DateTime<Utc>,
    ) -> Result<AllocatedMessage, AppError>;

    /// Optional high-throughput direct write path combining idempotency check, allocation,
    /// persistence, and sender read-cursor advancement. Returning `Ok(None)` falls back to
    /// `lookup_idempotency` + `allocate_under_lock`.
    async fn allocate_message_direct(
        &self,
        _input: &AllocateMessageInput,
        _server_msg_id: Uuid,
        _now: DateTime<Utc>,
        _idempotency_expires_at: DateTime<Utc>,
    ) -> Result<Option<AllocatedMessage>, AppError> {
        Ok(None)
    }

    /// Returns `true` when this store atomically advances the sender's read cursor on write so
    /// post-commit fanout can skip a redundant `UPDATE conversation_members`.
    fn advances_sender_read_cursor_on_write(&self) -> bool {
        false
    }
}

#[derive(Debug, FromRow)]
struct LockedConversationRow {
    head_seq_id: i64,
    timeline_epoch: i32,
}

/// `PostgreSQL` 18 implementation of [`SeqStore`] using sharded micro-batched CTE writes
/// on the hot path while retaining parameterized fallback queries.
#[derive(Debug, Clone)]
pub struct PgSeqStore {
    pool: PgPool,
    shards: Arc<OnceLock<Vec<mpsc::Sender<BatchRequest>>>>,
}

impl PgSeqStore {
    /// Creates a `PostgreSQL` sequence store backed by `pool`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            shards: Arc::new(OnceLock::new()),
        }
    }
}

#[async_trait]
impl SeqStore for PgSeqStore {
    async fn lookup_idempotency(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        client_msg_id: Uuid,
    ) -> Result<Option<IdempotencyRecord>, AppError> {
        sqlx::query_as::<_, IdempotencyRecord>(SQL_LOOKUP_IDEMPOTENCY)
            .bind(conversation_id)
            .bind(sender_id)
            .bind(client_msg_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)
    }

    async fn allocate_under_lock(
        &self,
        input: &AllocateMessageInput,
        server_msg_id: Uuid,
        now: DateTime<Utc>,
        idempotency_expires_at: DateTime<Utc>,
    ) -> Result<AllocatedMessage, AppError> {
        // MED-G2-01: Strictly DB-only transaction; zero external I/O inside FOR UPDATE lock.
        let mut tx = self.pool.begin().await.map_err(map_sqlx_error)?;

        let conv = sqlx::query_as::<_, LockedConversationRow>(SQL_LOCK_CONVERSATION)
            .bind(input.conversation_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx_error)?
            .ok_or(AppError::NotFound)?;

        if let Some(existing) = sqlx::query_as::<_, IdempotencyRecord>(SQL_LOOKUP_IDEMPOTENCY)
            .bind(input.conversation_id)
            .bind(input.sender_id)
            .bind(input.client_msg_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx_error)?
        {
            tx.commit().await.map_err(map_sqlx_error)?;
            return AllocatedMessage::from_idempotency(&existing);
        }

        let (next_seq_i64, timeline_epoch, allocated_seq_id) =
            compute_next_allocation_coords(conv.head_seq_id, conv.timeline_epoch)?;

        persist_new_message_tx(
            &mut tx,
            input,
            server_msg_id,
            conv.timeline_epoch,
            next_seq_i64,
            now,
            idempotency_expires_at,
        )
        .await?;

        tx.commit().await.map_err(map_sqlx_error)?;

        Ok(AllocatedMessage {
            conversation_id: input.conversation_id,
            client_msg_id: input.client_msg_id,
            server_msg_id,
            timeline_epoch,
            seq_id: allocated_seq_id,
            created_at: now,
            is_duplicate: false,
        })
    }

    async fn allocate_message_direct(
        &self,
        input: &AllocateMessageInput,
        server_msg_id: Uuid,
        now: DateTime<Utc>,
        idempotency_expires_at: DateTime<Utc>,
    ) -> Result<Option<AllocatedMessage>, AppError> {
        let allocated = batch_writer::enqueue_and_await(
            &self.pool,
            &self.shards,
            input,
            server_msg_id,
            now,
            idempotency_expires_at,
        )
        .await?;
        Ok(Some(allocated))
    }

    fn advances_sender_read_cursor_on_write(&self) -> bool {
        true
    }
}

async fn persist_new_message_tx(
    tx: &mut Transaction<'_, Postgres>,
    input: &AllocateMessageInput,
    server_msg_id: Uuid,
    timeline_epoch_i32: i32,
    next_seq_i64: i64,
    now: DateTime<Utc>,
    idempotency_expires_at: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(SQL_UPDATE_CONVERSATION_HEAD)
        .bind(input.conversation_id)
        .bind(next_seq_i64)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    sqlx::query(SQL_INSERT_IDEMPOTENCY)
        .bind(input.conversation_id)
        .bind(input.sender_id)
        .bind(input.client_msg_id)
        .bind(server_msg_id)
        .bind(timeline_epoch_i32)
        .bind(next_seq_i64)
        .bind(now)
        .bind(idempotency_expires_at)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    sqlx::query(SQL_INSERT_MESSAGE)
        .bind(input.conversation_id)
        .bind(timeline_epoch_i32)
        .bind(next_seq_i64)
        .bind(now)
        .bind(server_msg_id)
        .bind(input.sender_id)
        .bind(input.client_msg_id)
        .bind(input.msg_type.as_db_str())
        .bind(input.body_text.as_deref())
        .bind(input.media_id)
        .bind(input.reply_to_msg_id)
        .bind(input.normalized_metadata_json())
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    Ok(())
}

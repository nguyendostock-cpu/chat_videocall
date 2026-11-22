//! `PostgreSQL` 18 persistence adapter for partition-pruned Edit/Revoke & tombstones.

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

use chat_common::error::AppError;

use super::domain::{
    EditMessageInput, EditMessageOutcome, PartitionPruneWindow, RevokeMessageInput,
    convert_pk_coords, validate_edit_eligibility, validate_revoke_permission,
};
use crate::watermark::StoredTombstoneRow;

/// SQL: Verify actor membership & role in conversation (anti-IDOR).
pub const SQL_SELECT_MEMBER_ROLE: &str = "\
SELECT role \
FROM conversation_members \
WHERE conversation_id = $1 AND user_id = $2";

/// SQL: Partition-pruned point lookup hitting `PRIMARY KEY (conversation_id, timeline_epoch, seq_id, created_at)`.
pub const SQL_SELECT_MESSAGE_PK_PRUNED: &str = "\
SELECT m.conversation_id, \
       m.timeline_epoch, \
       m.seq_id, \
       m.created_at, \
       m.server_msg_id, \
       m.sender_id, \
       m.msg_type, \
       m.body_text, \
       m.media_id, \
       m.edited_at, \
       m.revoked_at, \
       mo.object_key AS media_object_key, \
       mo.thumbnail_object_key AS media_thumbnail_object_key \
FROM messages m \
LEFT JOIN media_objects mo ON mo.id = m.media_id \
WHERE m.conversation_id = $1 \
  AND m.timeline_epoch = $2 \
  AND m.seq_id = $3 \
  AND m.server_msg_id = $4 \
  AND m.created_at >= $5 \
  AND m.created_at < $6 \
FOR UPDATE OF m";

/// SQL: Partition-pruned update for `EditMessage` hitting the partitioned PK directly.
pub const SQL_UPDATE_EDIT_MESSAGE_PK_PRUNED: &str = "\
UPDATE messages \
SET body_text = $7, edited_at = $8 \
WHERE conversation_id = $1 \
  AND timeline_epoch = $2 \
  AND seq_id = $3 \
  AND server_msg_id = $4 \
  AND created_at >= $5 \
  AND created_at < $6 \
  AND revoked_at IS NULL";

/// SQL: Partition-pruned update for `RevokeMessage` clearing content and media link.
pub const SQL_UPDATE_REVOKE_MESSAGE_PK_PRUNED: &str = "\
UPDATE messages \
SET body_text = NULL, media_id = NULL, revoked_at = $7 \
WHERE conversation_id = $1 \
  AND timeline_epoch = $2 \
  AND seq_id = $3 \
  AND server_msg_id = $4 \
  AND created_at >= $5 \
  AND created_at < $6";

/// SQL: Mark linked media object revoked inside the DB transaction (S3 deletion runs post-COMMIT).
pub const SQL_MARK_MEDIA_OBJECT_REVOKED: &str = "\
UPDATE media_objects \
SET status = 'REVOKED', deleted_at = $2 \
WHERE id = $1";

/// SQL: Idempotent insert into `message_tombstones` returning monotonic `id BIGINT IDENTITY`.
pub const SQL_UPSERT_TOMBSTONE: &str = "\
INSERT INTO message_tombstones ( \
    conversation_id, server_msg_id, timeline_epoch, seq_id, revoked_by, revoked_at, expires_at \
) VALUES ($1, $2, $3, $4, $5, $6, $7) \
ON CONFLICT (conversation_id, server_msg_id) \
DO UPDATE SET conversation_id = EXCLUDED.conversation_id \
RETURNING id, conversation_id, server_msg_id, timeline_epoch, seq_id, revoked_by, revoked_at";

/// Persisted DB output of a message revocation before post-COMMIT media deletion & broker fanout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevokeDbCommit {
    pub tombstone: StoredTombstoneRow,
    pub media_keys_to_delete: Vec<String>,
}

/// Persistence boundary for [`super::TombstoneService`].
///
/// Implementations MUST perform zero S3/HTTP/Broker I/O inside DB transactions (`MED-G2-01`).
#[async_trait]
pub trait TombstoneStore: Send + Sync + fmt::Debug {
    /// Atomically verifies membership, authorship, `TEXT` type, and `edit_window_secs`, then
    /// updates `messages.body_text` & `edited_at` using partition-pruned PK coordinates.
    async fn edit_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &EditMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        edit_window_secs: u64,
    ) -> Result<EditMessageOutcome, AppError>;

    /// Atomically verifies membership and permission (author or `OWNER`/`ADMIN`), clears
    /// message content/media link, marks `media_objects.status = 'REVOKED'`, inserts a
    /// `message_tombstones` row (`id BIGINT IDENTITY`), and returns media keys to delete
    /// strictly post-COMMIT.
    async fn revoke_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &RevokeMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        tombstone_expires_at: DateTime<Utc>,
    ) -> Result<RevokeDbCommit, AppError>;
}

/// Internal DB row fetched during partition-pruned Edit/Revoke lookup.
#[derive(Debug, Clone, FromRow)]
struct PrunedMessageRow {
    conversation_id: Uuid,
    timeline_epoch: i32,
    seq_id: i64,
    created_at: DateTime<Utc>,
    server_msg_id: Uuid,
    sender_id: Uuid,
    msg_type: String,
    #[allow(dead_code)]
    body_text: Option<String>,
    media_id: Option<Uuid>,
    #[allow(dead_code)]
    edited_at: Option<DateTime<Utc>>,
    revoked_at: Option<DateTime<Utc>>,
    media_object_key: Option<String>,
    media_thumbnail_object_key: Option<String>,
}

/// `PostgreSQL` 18 implementation of [`TombstoneStore`] using runtime `sqlx::query`/`query_as`.
#[derive(Debug, Clone)]
pub struct PgTombstoneStore {
    pool: PgPool,
}

impl PgTombstoneStore {
    /// Creates a `PostgreSQL` tombstone store backed by `pool`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl TombstoneStore for PgTombstoneStore {
    async fn edit_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &EditMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        edit_window_secs: u64,
    ) -> Result<EditMessageOutcome, AppError> {
        let (epoch_i32, seq_i64) = convert_pk_coords(input.timeline_epoch, input.seq_id)?;
        let mut tx = begin_tx(&self.pool).await?;

        let _role = fetch_member_role_tx(&mut tx, input.conversation_id, actor_user_id).await?;
        let msg = lock_pruned_message_tx(
            &mut tx,
            input.conversation_id,
            epoch_i32,
            seq_i64,
            input.server_msg_id,
            window,
        )
        .await?;

        validate_edit_eligibility(
            actor_user_id,
            msg.sender_id,
            &msg.msg_type,
            msg.created_at,
            msg.revoked_at,
            now,
            edit_window_secs,
        )?;

        sqlx::query(SQL_UPDATE_EDIT_MESSAGE_PK_PRUNED)
            .bind(input.conversation_id)
            .bind(epoch_i32)
            .bind(seq_i64)
            .bind(input.server_msg_id)
            .bind(window.start_inclusive)
            .bind(window.end_exclusive)
            .bind(&input.new_body_text)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(EditMessageOutcome {
            conversation_id: msg.conversation_id,
            server_msg_id: msg.server_msg_id,
            new_body_text: input.new_body_text.clone(),
            edited_at: now,
        })
    }

    async fn revoke_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &RevokeMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        tombstone_expires_at: DateTime<Utc>,
    ) -> Result<RevokeDbCommit, AppError> {
        let (epoch_i32, seq_i64) = convert_pk_coords(input.timeline_epoch, input.seq_id)?;
        let mut tx = begin_tx(&self.pool).await?;

        let role = fetch_member_role_tx(&mut tx, input.conversation_id, actor_user_id).await?;
        let msg = lock_pruned_message_tx(
            &mut tx,
            input.conversation_id,
            epoch_i32,
            seq_i64,
            input.server_msg_id,
            window,
        )
        .await?;

        validate_revoke_permission(actor_user_id, msg.sender_id, &role)?;

        let media_keys = mark_media_revoked_tx(&mut tx, &msg, now).await?;
        clear_revoked_message_tx(&mut tx, input, epoch_i32, seq_i64, window, &msg, now).await?;
        let tombstone =
            upsert_tombstone_tx(&mut tx, &msg, actor_user_id, now, tombstone_expires_at).await?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(RevokeDbCommit {
            tombstone,
            media_keys_to_delete: media_keys,
        })
    }
}

async fn begin_tx(pool: &PgPool) -> Result<Transaction<'_, Postgres>, AppError> {
    pool.begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
}

async fn fetch_member_role_tx(
    tx: &mut Transaction<'_, Postgres>,
    conversation_id: Uuid,
    actor_user_id: Uuid,
) -> Result<String, AppError> {
    let row: Option<(String,)> = sqlx::query_as(SQL_SELECT_MEMBER_ROLE)
        .bind(conversation_id)
        .bind(actor_user_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    row.map(|(role,)| role).ok_or(AppError::Forbidden)
}

async fn lock_pruned_message_tx(
    tx: &mut Transaction<'_, Postgres>,
    conversation_id: Uuid,
    epoch_i32: i32,
    seq_i64: i64,
    server_msg_id: Uuid,
    window: PartitionPruneWindow,
) -> Result<PrunedMessageRow, AppError> {
    sqlx::query_as::<_, PrunedMessageRow>(SQL_SELECT_MESSAGE_PK_PRUNED)
        .bind(conversation_id)
        .bind(epoch_i32)
        .bind(seq_i64)
        .bind(server_msg_id)
        .bind(window.start_inclusive)
        .bind(window.end_exclusive)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?
        .ok_or(AppError::NotFound)
}

async fn mark_media_revoked_tx(
    tx: &mut Transaction<'_, Postgres>,
    msg: &PrunedMessageRow,
    now: DateTime<Utc>,
) -> Result<Vec<String>, AppError> {
    let Some(media_id) = msg.media_id else {
        return Ok(Vec::new());
    };
    sqlx::query(SQL_MARK_MEDIA_OBJECT_REVOKED)
        .bind(media_id)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    let mut keys = Vec::with_capacity(2);
    if let Some(key) = &msg.media_object_key {
        keys.push(key.clone());
    }
    if let Some(thumb_key) = &msg.media_thumbnail_object_key {
        keys.push(thumb_key.clone());
    }
    Ok(keys)
}

async fn clear_revoked_message_tx(
    tx: &mut Transaction<'_, Postgres>,
    input: &RevokeMessageInput,
    epoch_i32: i32,
    seq_i64: i64,
    window: PartitionPruneWindow,
    msg: &PrunedMessageRow,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    if msg.revoked_at.is_some() {
        return Ok(());
    }
    sqlx::query(SQL_UPDATE_REVOKE_MESSAGE_PK_PRUNED)
        .bind(input.conversation_id)
        .bind(epoch_i32)
        .bind(seq_i64)
        .bind(input.server_msg_id)
        .bind(window.start_inclusive)
        .bind(window.end_exclusive)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(())
}

async fn upsert_tombstone_tx(
    tx: &mut Transaction<'_, Postgres>,
    msg: &PrunedMessageRow,
    actor_user_id: Uuid,
    now: DateTime<Utc>,
    tombstone_expires_at: DateTime<Utc>,
) -> Result<StoredTombstoneRow, AppError> {
    sqlx::query_as::<_, StoredTombstoneRow>(SQL_UPSERT_TOMBSTONE)
        .bind(msg.conversation_id)
        .bind(msg.server_msg_id)
        .bind(msg.timeline_epoch)
        .bind(msg.seq_id)
        .bind(actor_user_id)
        .bind(now)
        .bind(tombstone_expires_at)
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
}

//! Atomic `PostgreSQL` ciphertext message allocation (`messages.e2ee_ciphertext`) (`US-033`, `WP-37`).

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::super::types::{AllocateE2eeMessageInput, AllocateE2eeMessageResult};

const SQL_IS_MEMBER: &str = "\
SELECT 1 \
FROM conversation_members \
WHERE conversation_id = $1 AND user_id = $2";

const SQL_FIND_IDEMPOTENCY: &str = "\
SELECT seq_id, timeline_epoch, msg_created_at \
FROM message_idempotency \
WHERE conversation_id = $1 AND sender_id = $2 AND client_msg_id = $3";

const SQL_LOCK_CONVERSATION: &str = "\
SELECT head_seq_id, timeline_epoch \
FROM conversations \
WHERE id = $1 \
FOR UPDATE";

const SQL_INSERT_E2EE_MESSAGE: &str = "\
INSERT INTO messages ( \
    conversation_id, timeline_epoch, seq_id, created_at, \
    server_msg_id, sender_id, client_msg_id, msg_type, \
    body_text, e2ee_ciphertext, media_id, reply_to_msg_id, metadata_json \
) VALUES ( \
    $1, $2, $3, $4, $5, $6, $7, $8, NULL, $9, $10, NULL, '{}'::JSONB \
)";

const SQL_INSERT_IDEMPOTENCY: &str = "\
INSERT INTO message_idempotency ( \
    conversation_id, sender_id, client_msg_id, server_msg_id, \
    timeline_epoch, seq_id, msg_created_at, expires_at \
) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)";

const SQL_UPDATE_CONVERSATION_HEAD: &str = "\
UPDATE conversations \
SET head_seq_id = $2, last_message_at = $3, updated_at = $3 \
WHERE id = $1";

const SQL_ADVANCE_SENDER_READ: &str = "\
UPDATE conversation_members \
SET last_read_seq_id = GREATEST(last_read_seq_id, $3) \
WHERE conversation_id = $1 AND user_id = $2";

/// Atomically allocates `seq_id` and persists an E2EE ciphertext message with `body_text = NULL`.
pub(super) async fn pg_allocate_e2ee_message(
    pool: &PgPool,
    input: &AllocateE2eeMessageInput,
) -> Result<AllocateE2eeMessageResult, AppError> {
    let member: Option<(i32,)> = sqlx::query_as(SQL_IS_MEMBER)
        .bind(input.conversation_id)
        .bind(input.sender_user_id)
        .fetch_optional(pool)
        .await
        .map_err(map_sqlx_error)?;
    if member.is_none() {
        return Err(AppError::Forbidden);
    }

    if let Some(existing) = lookup_idempotency(
        pool,
        input.conversation_id,
        input.sender_user_id,
        input.client_msg_id,
    )
    .await?
    {
        return Ok(existing);
    }

    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;
    let locked: Option<(i64, i32)> = sqlx::query_as(SQL_LOCK_CONVERSATION)
        .bind(input.conversation_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    let Some((head_seq_id, timeline_epoch)) = locked else {
        return Err(AppError::NotFound);
    };

    let existing_in_tx: Option<(i64, i32, DateTime<Utc>)> = sqlx::query_as(SQL_FIND_IDEMPOTENCY)
        .bind(input.conversation_id)
        .bind(input.sender_user_id)
        .bind(input.client_msg_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    if let Some((seq_id, epoch, created_at)) = existing_in_tx {
        tx.commit().await.map_err(map_sqlx_error)?;
        return Ok(AllocateE2eeMessageResult {
            seq_id,
            timeline_epoch: epoch,
            created_at,
            deduplicated: true,
        });
    }

    let next_seq_id = head_seq_id.saturating_add(1);
    persist_e2ee_message_in_tx(&mut tx, input, next_seq_id, timeline_epoch).await?;
    tx.commit().await.map_err(map_sqlx_error)?;
    Ok(AllocateE2eeMessageResult {
        seq_id: next_seq_id,
        timeline_epoch,
        created_at: input.now,
        deduplicated: false,
    })
}

async fn persist_e2ee_message_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    input: &AllocateE2eeMessageInput,
    next_seq_id: i64,
    timeline_epoch: i32,
) -> Result<(), AppError> {
    let server_msg_id = Uuid::now_v7();
    sqlx::query(SQL_UPDATE_CONVERSATION_HEAD)
        .bind(input.conversation_id)
        .bind(next_seq_id)
        .bind(input.now)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    sqlx::query(SQL_INSERT_IDEMPOTENCY)
        .bind(input.conversation_id)
        .bind(input.sender_user_id)
        .bind(input.client_msg_id)
        .bind(server_msg_id)
        .bind(timeline_epoch)
        .bind(next_seq_id)
        .bind(input.now)
        .bind(input.expires_at)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    sqlx::query(SQL_INSERT_E2EE_MESSAGE)
        .bind(input.conversation_id)
        .bind(timeline_epoch)
        .bind(next_seq_id)
        .bind(input.now)
        .bind(server_msg_id)
        .bind(input.sender_user_id)
        .bind(input.client_msg_id)
        .bind(&input.msg_type)
        .bind(&input.e2ee_ciphertext)
        .bind(input.media_id)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    sqlx::query(SQL_ADVANCE_SENDER_READ)
        .bind(input.conversation_id)
        .bind(input.sender_user_id)
        .bind(next_seq_id)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;
    Ok(())
}

async fn lookup_idempotency(
    pool: &PgPool,
    conversation_id: Uuid,
    sender_user_id: Uuid,
    client_msg_id: Uuid,
) -> Result<Option<AllocateE2eeMessageResult>, AppError> {
    let row: Option<(i64, i32, DateTime<Utc>)> = sqlx::query_as(SQL_FIND_IDEMPOTENCY)
        .bind(conversation_id)
        .bind(sender_user_id)
        .bind(client_msg_id)
        .fetch_optional(pool)
        .await
        .map_err(map_sqlx_error)?;
    Ok(row.map(
        |(seq_id, timeline_epoch, created_at)| AllocateE2eeMessageResult {
            seq_id,
            timeline_epoch,
            created_at,
            deduplicated: true,
        },
    ))
}

//! Parameterized `PostgreSQL` 18 SQL statements and row decoding for sharded micro-batched
//! sequence allocation (`BUG-P1-005`).

use chrono::{DateTime, Utc};
use sqlx::FromRow;
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::domain::AllocatedMessage;

/// Locks all distinct conversations in a batch in ascending UUID order to prevent deadlocks
/// and refresh the `READ COMMITTED` snapshot before executing [`SQL_BATCH_ALLOCATE_CTE`].
pub(super) const SQL_LOCK_CONVERSATIONS_BATCH: &str = "\
SELECT id, head_seq_id, timeline_epoch \
FROM conversations \
WHERE id = ANY($1::UUID[]) \
ORDER BY id ASC \
FOR UPDATE";

/// Single-roundtrip atomic write CTE that resolves idempotency, allocates gap-free `seq_id`s
/// via `ROW_NUMBER()`, updates `conversations.head_seq_id`, inserts `message_idempotency` and
/// partitioned `messages`, and advances sender `conversation_members.last_read_seq_id`.
pub(super) const SQL_BATCH_ALLOCATE_CTE: &str = "\
WITH input_rows AS (
    SELECT
        t.ord,
        t.conversation_id,
        t.sender_id,
        t.client_msg_id,
        t.server_msg_id,
        t.msg_type,
        t.body_text,
        t.media_id,
        t.reply_to_msg_id,
        t.metadata_json,
        t.created_at,
        t.expires_at
    FROM UNNEST(
        $1::INT[],
        $2::UUID[],
        $3::UUID[],
        $4::UUID[],
        $5::UUID[],
        $6::TEXT[],
        $7::TEXT[],
        $8::UUID[],
        $9::UUID[],
        $10::TEXT[],
        $11::TIMESTAMPTZ[],
        $12::TIMESTAMPTZ[]
    ) AS t(
        ord, conversation_id, sender_id, client_msg_id, server_msg_id,
        msg_type, body_text, media_id, reply_to_msg_id, metadata_json,
        created_at, expires_at
    )
),
resolved AS (
    SELECT
        i.ord,
        i.conversation_id,
        i.sender_id,
        i.client_msg_id,
        i.server_msg_id AS new_server_msg_id,
        i.msg_type,
        i.body_text,
        i.media_id,
        i.reply_to_msg_id,
        i.metadata_json,
        i.created_at AS new_created_at,
        i.expires_at,
        (c.id IS NOT NULL) AS conv_exists,
        c.head_seq_id,
        c.timeline_epoch AS conv_epoch,
        mi.server_msg_id AS existing_server_msg_id,
        mi.timeline_epoch AS existing_epoch,
        mi.seq_id AS existing_seq_id,
        mi.msg_created_at AS existing_created_at
    FROM input_rows i
    LEFT JOIN conversations c
      ON c.id = i.conversation_id
    LEFT JOIN message_idempotency mi
      ON mi.conversation_id = i.conversation_id
     AND mi.sender_id = i.sender_id
     AND mi.client_msg_id = i.client_msg_id
),
new_allocs AS (
    SELECT
        r.ord,
        r.conversation_id,
        r.sender_id,
        r.client_msg_id,
        r.new_server_msg_id AS server_msg_id,
        r.conv_epoch AS timeline_epoch,
        (r.head_seq_id + ROW_NUMBER() OVER (
            PARTITION BY r.conversation_id
            ORDER BY r.ord
        ))::BIGINT AS seq_id,
        r.msg_type,
        r.body_text,
        r.media_id,
        r.reply_to_msg_id,
        r.metadata_json,
        r.new_created_at AS created_at,
        r.expires_at
    FROM resolved r
    WHERE r.conv_exists
      AND r.existing_server_msg_id IS NULL
),
conv_updates AS (
    SELECT
        conversation_id,
        MAX(seq_id) AS new_head_seq_id,
        MAX(created_at) AS max_created_at
    FROM new_allocs
    GROUP BY conversation_id
),
upd_convs AS (
    UPDATE conversations c
    SET head_seq_id = u.new_head_seq_id,
        last_message_at = GREATEST(COALESCE(c.last_message_at, u.max_created_at), u.max_created_at),
        updated_at = u.max_created_at
    FROM conv_updates u
    WHERE c.id = u.conversation_id
    RETURNING c.id
),
ins_idem AS (
    INSERT INTO message_idempotency (
        conversation_id, sender_id, client_msg_id, server_msg_id,
        timeline_epoch, seq_id, msg_created_at, expires_at
    )
    SELECT
        conversation_id, sender_id, client_msg_id, server_msg_id,
        timeline_epoch, seq_id, created_at, expires_at
    FROM new_allocs
    RETURNING conversation_id
),
ins_msgs AS (
    INSERT INTO messages (
        conversation_id, timeline_epoch, seq_id, created_at,
        server_msg_id, sender_id, client_msg_id, msg_type,
        body_text, media_id, reply_to_msg_id, metadata_json
    )
    SELECT
        conversation_id, timeline_epoch, seq_id, created_at,
        server_msg_id, sender_id, client_msg_id, msg_type,
        body_text, media_id, reply_to_msg_id, metadata_json::JSONB
    FROM new_allocs
    RETURNING conversation_id
),
sender_cursors AS (
    SELECT
        conversation_id,
        sender_id,
        MAX(timeline_epoch) AS target_epoch,
        MAX(seq_id) AS target_seq_id
    FROM new_allocs
    GROUP BY conversation_id, sender_id
),
upd_cursors AS (
    UPDATE conversation_members cm
    SET last_read_epoch = sc.target_epoch,
        last_read_seq_id = sc.target_seq_id
    FROM sender_cursors sc
    WHERE cm.conversation_id = sc.conversation_id
      AND cm.user_id = sc.sender_id
      AND (
          cm.last_read_epoch < sc.target_epoch
          OR (cm.last_read_epoch = sc.target_epoch AND cm.last_read_seq_id < sc.target_seq_id)
      )
    RETURNING cm.conversation_id
)
SELECT
    r.ord,
    r.conv_exists,
    COALESCE(r.existing_server_msg_id, na.server_msg_id) AS server_msg_id,
    COALESCE(r.existing_epoch, na.timeline_epoch) AS timeline_epoch,
    COALESCE(r.existing_seq_id, na.seq_id) AS seq_id,
    COALESCE(r.existing_created_at, na.created_at) AS msg_created_at,
    (r.existing_server_msg_id IS NOT NULL) AS is_duplicate
FROM resolved r
LEFT JOIN new_allocs na
  ON na.ord = r.ord
ORDER BY r.ord ASC";

#[derive(Debug, FromRow)]
pub(super) struct BatchAllocRow {
    pub(super) ord: i32,
    pub(super) conv_exists: bool,
    pub(super) server_msg_id: Option<Uuid>,
    pub(super) timeline_epoch: Option<i32>,
    pub(super) seq_id: Option<i64>,
    pub(super) msg_created_at: Option<DateTime<Utc>>,
    pub(super) is_duplicate: bool,
}

pub(super) fn decode_alloc_row(
    row: Option<BatchAllocRow>,
    conversation_id: Uuid,
    client_msg_id: Uuid,
) -> Result<AllocatedMessage, AppError> {
    let Some(row) = row else {
        return Err(AppError::Internal(Box::new(std::io::Error::other(
            "missing batch allocation result row",
        ))));
    };
    if !row.conv_exists {
        return Err(AppError::NotFound);
    }
    let server_msg_id = row.server_msg_id.ok_or_else(|| {
        AppError::Internal(Box::new(std::io::Error::other("missing server_msg_id")))
    })?;
    let timeline_epoch = row
        .timeline_epoch
        .and_then(|e| u32::try_from(e).ok())
        .ok_or_else(|| {
            AppError::Internal(Box::new(std::io::Error::other("invalid timeline_epoch")))
        })?;
    let seq_id = row
        .seq_id
        .and_then(|s| u64::try_from(s).ok())
        .ok_or_else(|| AppError::Internal(Box::new(std::io::Error::other("invalid seq_id"))))?;
    let created_at = row.msg_created_at.ok_or_else(|| {
        AppError::Internal(Box::new(std::io::Error::other("missing msg_created_at")))
    })?;

    Ok(AllocatedMessage {
        conversation_id,
        client_msg_id,
        server_msg_id,
        timeline_epoch,
        seq_id,
        created_at,
        is_duplicate: row.is_duplicate,
    })
}

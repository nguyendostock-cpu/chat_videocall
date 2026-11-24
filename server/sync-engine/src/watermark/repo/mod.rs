//! Persistence contract and SQL constants for [`super::WatermarkSyncService`].

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;

use super::types::{
    LateralInlineTarget, NormalizedReadCursor, StoredMessageRow, StoredTombstoneRow,
    UserConversationState,
};

mod pg;

pub use pg::PgWatermarkStore;

/// SQL: Batched snapshot of all conversations a user belongs to (`idx_conversation_members_user_conv`).
pub const SQL_FETCH_USER_CONVERSATIONS: &str = "\
SELECT c.id AS conversation_id, \
       c.head_seq_id, \
       c.min_retained_seq_id, \
       c.timeline_epoch, \
       c.last_message_at, \
       m.last_read_seq_id, \
       m.last_read_epoch \
FROM conversation_members m \
INNER JOIN conversations c ON c.id = m.conversation_id \
WHERE m.user_id = $1 \
ORDER BY c.last_message_at DESC NULLS LAST, c.id ASC";

/// SQL: Single `JOIN LATERAL` query fetching inline delta messages for at most 10 hottest rooms (`MED-G2-03`).
pub const SQL_FETCH_INLINE_MESSAGES_LATERAL: &str = "\
SELECT m.server_msg_id, \
       m.client_msg_id, \
       m.conversation_id, \
       m.timeline_epoch, \
       m.seq_id, \
       m.sender_id, \
       m.msg_type, \
       m.body_text, \
       m.e2ee_ciphertext, \
       m.media_id, \
       m.reply_to_msg_id, \
       m.metadata_json::TEXT AS metadata_json, \
       m.created_at, \
       m.edited_at, \
       m.revoked_at, \
       mo.file_name AS media_file_name, \
       mo.detected_mime AS media_mime_type, \
       COALESCE(mo.actual_size_bytes, mo.declared_size_bytes) AS media_size_bytes, \
       mo.width AS media_width, \
       mo.height AS media_height, \
       (mo.thumbnail_object_key IS NOT NULL) AS media_has_thumbnail \
FROM UNNEST($1::UUID[], $2::INT[], $3::BIGINT[]) \
     AS req(conversation_id, timeline_epoch, local_last_seq) \
JOIN LATERAL ( \
    SELECT msg.server_msg_id, \
           msg.client_msg_id, \
           msg.conversation_id, \
           msg.timeline_epoch, \
           msg.seq_id, \
           msg.sender_id, \
           msg.msg_type, \
           msg.body_text, \
           msg.e2ee_ciphertext, \
           msg.media_id, \
           msg.reply_to_msg_id, \
           msg.metadata_json, \
           msg.created_at, \
           msg.edited_at, \
           msg.revoked_at \
    FROM messages msg \
    WHERE msg.conversation_id = req.conversation_id \
      AND msg.timeline_epoch = req.timeline_epoch \
      AND msg.seq_id > req.local_last_seq \
    ORDER BY msg.seq_id ASC \
    LIMIT $4 \
) m ON TRUE \
LEFT JOIN media_objects mo ON mo.id = m.media_id AND mo.conversation_id = m.conversation_id AND mo.usage_scope = 'MESSAGE' \
ORDER BY m.conversation_id ASC, m.seq_id ASC";

/// SQL: Monotonic revocation tombstones query using `idx_message_tombstones_conv_id` (`HRK-G2-02`).
pub const SQL_FETCH_TOMBSTONES_SINCE: &str = "\
SELECT id, conversation_id, server_msg_id, timeline_epoch, seq_id, revoked_by, revoked_at \
FROM message_tombstones \
WHERE conversation_id = ANY($1::UUID[]) \
  AND id > $2 \
ORDER BY id ASC \
LIMIT $3";

/// SQL: Offline edited messages query using `idx_messages_conv_edited` with `>= 5000ms` lookback (`BLK-G2-03`).
pub const SQL_FETCH_EDITED_MESSAGES_SINCE: &str = "\
SELECT m.server_msg_id, \
       m.client_msg_id, \
       m.conversation_id, \
       m.timeline_epoch, \
       m.seq_id, \
       m.sender_id, \
       m.msg_type, \
       m.body_text, \
       m.e2ee_ciphertext, \
       m.media_id, \
       m.reply_to_msg_id, \
       m.metadata_json::TEXT AS metadata_json, \
       m.created_at, \
       m.edited_at, \
       m.revoked_at, \
       mo.file_name AS media_file_name, \
       mo.detected_mime AS media_mime_type, \
       COALESCE(mo.actual_size_bytes, mo.declared_size_bytes) AS media_size_bytes, \
       mo.width AS media_width, \
       mo.height AS media_height, \
       (mo.thumbnail_object_key IS NOT NULL) AS media_has_thumbnail \
FROM messages m \
LEFT JOIN media_objects mo ON mo.id = m.media_id AND mo.conversation_id = m.conversation_id AND mo.usage_scope = 'MESSAGE' \
WHERE m.conversation_id = ANY($1::UUID[]) \
  AND m.edited_at IS NOT NULL \
  AND m.edited_at >= $2 \
  AND m.revoked_at IS NULL \
ORDER BY m.edited_at ASC, m.seq_id ASC \
LIMIT $3";

/// SQL: Forward-only read cursor update executed strictly in `conversation_id ASC` order (`MED-G2-01`).
pub const SQL_UPDATE_MEMBER_READ_CURSOR: &str = "\
UPDATE conversation_members \
SET last_read_epoch = $3, last_read_seq_id = $4 \
WHERE conversation_id = $1 \
  AND user_id = $2 \
  AND ( \
      last_read_epoch < $3 \
      OR (last_read_epoch = $3 AND last_read_seq_id < $4) \
  )";

/// SQL: Membership verification for `FetchDeltaRange` (anti-IDOR).
pub const SQL_CHECK_MEMBERSHIP: &str = "\
SELECT 1 \
FROM conversation_members \
WHERE conversation_id = $1 AND user_id = $2";

/// SQL: Paginated delta range query (`<= 200` rows per batch) using `idx_messages_conv_epoch_seq`.
pub const SQL_FETCH_DELTA_RANGE: &str = "\
SELECT m.server_msg_id, \
       m.client_msg_id, \
       m.conversation_id, \
       m.timeline_epoch, \
       m.seq_id, \
       m.sender_id, \
       m.msg_type, \
       m.body_text, \
       m.e2ee_ciphertext, \
       m.media_id, \
       m.reply_to_msg_id, \
       m.metadata_json::TEXT AS metadata_json, \
       m.created_at, \
       m.edited_at, \
       m.revoked_at, \
       mo.file_name AS media_file_name, \
       mo.detected_mime AS media_mime_type, \
       COALESCE(mo.actual_size_bytes, mo.declared_size_bytes) AS media_size_bytes, \
       mo.width AS media_width, \
       mo.height AS media_height, \
       (mo.thumbnail_object_key IS NOT NULL) AS media_has_thumbnail \
FROM messages m \
LEFT JOIN media_objects mo ON mo.id = m.media_id AND mo.conversation_id = m.conversation_id AND mo.usage_scope = 'MESSAGE' \
WHERE m.conversation_id = $1 \
  AND m.timeline_epoch = $2 \
  AND m.seq_id >= $3 \
  AND ($4 = 0 OR m.seq_id <= $4) \
ORDER BY m.seq_id ASC \
LIMIT $5";

/// Persistence boundary for [`super::WatermarkSyncService`].
#[async_trait]
pub trait WatermarkStore: Send + Sync + fmt::Debug {
    /// Fetches all conversations where `user_id` is currently a member in 1 query.
    async fn fetch_user_conversations(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<UserConversationState>, AppError>;

    /// Fetches inline delta messages for at most 10 hot rooms using ONE single `JOIN LATERAL` query.
    async fn fetch_inline_messages_lateral(
        &self,
        targets: &[LateralInlineTarget],
        per_room_limit: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError>;

    /// Fetches tombstones strictly after `last_tombstone_id` ordered by `id ASC`.
    async fn fetch_tombstones_since(
        &self,
        conversation_ids: &[Uuid],
        last_tombstone_id: u64,
    ) -> Result<Vec<StoredTombstoneRow>, AppError>;

    /// Fetches edited non-revoked messages with `edited_at >= since_utc` (`idx_messages_conv_edited`).
    async fn fetch_edited_messages_since(
        &self,
        conversation_ids: &[Uuid],
        since_utc: DateTime<Utc>,
    ) -> Result<Vec<StoredMessageRow>, AppError>;

    /// Applies pre-sorted (`conversation_id ASC`) forward-only read cursor updates in 1 transaction.
    async fn apply_sorted_read_acks(
        &self,
        user_id: Uuid,
        sorted_cursors: &[NormalizedReadCursor],
    ) -> Result<u64, AppError>;

    /// Verifies membership before returning paginated delta messages.
    async fn is_conversation_member(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, AppError>;

    /// Fetches up to `limit_plus_one` messages in `[from_seq_inclusive..=to_seq_inclusive]`.
    async fn fetch_delta_range_rows(
        &self,
        conversation_id: Uuid,
        timeline_epoch: u32,
        from_seq_inclusive: u64,
        to_seq_inclusive: u64,
        limit_plus_one: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError>;
}

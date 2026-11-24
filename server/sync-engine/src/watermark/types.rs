//! Domain constants, validated inputs, and projected row models for watermark sync.

use chrono::{DateTime, Utc};
use sqlx::FromRow;
use uuid::Uuid;

use chat_proto::v1 as proto;

/// Hard upper bound on rooms batched in a single `SyncWatermarksRequest` (`Guardrail #1`).
pub const MAX_WATERMARK_ROOMS: usize = 500;
/// Maximum number of active rooms eligible for inline delta messages in one `JOIN LATERAL` (`MED-G2-03`).
pub const MAX_INLINE_HOT_ROOMS: usize = 10;
/// Default number of inline messages per hot room when client sends `inline_delta_threshold == 0`.
pub const DEFAULT_INLINE_DELTA_THRESHOLD: u32 = 20;
/// Upper bound on `inline_delta_threshold` per hot room to cap response frame size.
pub const MAX_INLINE_DELTA_THRESHOLD: u32 = 50;
/// Safety overlap lookback window in milliseconds for `last_edit_cursor_ms` (`BLK-G2-03`).
pub const EDIT_CURSOR_LOOKBACK_MS: i64 = 5_000;
/// Default page size for `FetchDeltaRange`.
pub const DEFAULT_DELTA_PAGE_LIMIT: u32 = 100;
/// Hard maximum page size for `FetchDeltaRange` (`api-design.md` §2.2).
pub const MAX_DELTA_PAGE_LIMIT: u32 = 200;
/// Maximum read cursors accepted in a single `BatchReadAck`.
pub const MAX_READ_ACK_CURSORS: usize = 500;
/// Maximum tombstones returned in a single watermark sync frame.
pub const MAX_TOMBSTONES_PER_SYNC: i64 = 1_000;
/// Maximum edited messages returned in a single watermark sync frame.
pub const MAX_EDITED_MESSAGES_PER_SYNC: i64 = 500;

/// Validated, deduplicated read cursor sorted by `conversation_id ASC` (`MED-G2-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NormalizedReadCursor {
    pub conversation_id: Uuid,
    pub timeline_epoch: u32,
    pub last_read_seq_id: u64,
}

/// Persistent conversation snapshot joined with `conversation_members`.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct UserConversationState {
    pub conversation_id: Uuid,
    pub head_seq_id: i64,
    pub min_retained_seq_id: i64,
    pub timeline_epoch: i32,
    pub last_message_at: Option<DateTime<Utc>>,
    pub last_read_seq_id: i64,
    pub last_read_epoch: i32,
}

/// Target room descriptor fed into the single `JOIN LATERAL` inline query (max 10 rooms).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LateralInlineTarget {
    pub conversation_id: Uuid,
    pub timeline_epoch: u32,
    pub local_last_seq: u64,
}

/// Message row projected from `messages LEFT JOIN media_objects`.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct StoredMessageRow {
    pub server_msg_id: Uuid,
    pub client_msg_id: Uuid,
    pub conversation_id: Uuid,
    pub timeline_epoch: i32,
    pub seq_id: i64,
    pub sender_id: Uuid,
    pub msg_type: String,
    pub body_text: Option<String>,
    pub e2ee_ciphertext: Option<Vec<u8>>,
    pub media_id: Option<Uuid>,
    pub reply_to_msg_id: Option<Uuid>,
    pub metadata_json: String,
    pub created_at: DateTime<Utc>,
    pub edited_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub media_file_name: Option<String>,
    pub media_mime_type: Option<String>,
    pub media_size_bytes: Option<i64>,
    pub media_width: Option<i32>,
    pub media_height: Option<i32>,
    pub media_has_thumbnail: Option<bool>,
}

/// Tombstone row projected from `message_tombstones`.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct StoredTombstoneRow {
    pub id: i64,
    pub conversation_id: Uuid,
    pub server_msg_id: Uuid,
    pub timeline_epoch: i32,
    pub seq_id: i64,
    pub revoked_by: Option<Uuid>,
    pub revoked_at: DateTime<Utc>,
}

/// Intermediate classified room state used while assembling [`proto::RoomSyncStatus`].
pub(super) struct EvaluatedRoom {
    pub(super) conversation_id: Uuid,
    pub(super) directive: proto::SyncDirective,
    pub(super) server_epoch: u32,
    pub(super) server_head_seq: u64,
    pub(super) min_retained_seq: u64,
    pub(super) last_read_seq_id: u64,
    pub(super) unread_count: u32,
    pub(super) local_last_seq: u64,
}

/// Validated coordinates extracted from [`proto::FetchDeltaRangeRequest`].
pub(super) struct ValidatedDeltaRangeRequest {
    pub(super) conversation_id: Uuid,
    pub(super) timeline_epoch: u32,
    pub(super) from_seq_inclusive: u64,
    pub(super) to_seq_inclusive: u64,
    pub(super) limit: u32,
}

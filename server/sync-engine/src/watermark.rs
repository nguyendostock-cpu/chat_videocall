//! Batched watermark sync evaluator, single `JOIN LATERAL` inline cap, `BatchReadAck` deadlock
//! prevention, and paginated `FetchDeltaRange` (`WP-01`, `US-013`, `US-014`).
//!
//! Enforces all Gate 2 architectural invariants:
//! - Max 500 rooms per `SyncWatermarksRequest` (`Guardrail #1`).
//! - Exact 4-branch `min_retained_seq_id` state machine (`UP_TO_DATE`, `DELTA_AVAILABLE`,
//!   `SYNC_GAP_EXPIRED`, `TIMELINE_EPOCH_RESET`) with 0 false alarms on rooms idle > 30 days.
//! - Monotonic `last_tombstone_id` (`message_tombstones.id`) + `removed_conversation_ids` (`HRK-G2-02`).
//! - Offline edited message sync via `last_edit_cursor_ms` with `>= 5000ms` safety lookback window
//!   backed by `idx_messages_conv_edited` (`BLK-G2-03`).
//! - Single `JOIN LATERAL` query capped at 10 hottest active rooms for `inline_messages` (`MED-G2-03`).
//! - `BatchReadAck` strictly sorted by `conversation_id ASC` before `UPDATE` (`MED-G2-01`).
//! - `FetchDeltaRange` paginated at `<= 200` messages/batch with strict membership RBAC check.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use chat_common::clock::{Clock, SystemClock};
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chrono::{DateTime, TimeZone, Utc};
use sqlx::{FromRow, PgPool};
use tracing::debug;
use uuid::Uuid;

use crate::seq_allocator::MessageKind;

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
LEFT JOIN media_objects mo ON mo.id = m.media_id \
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
LEFT JOIN media_objects mo ON mo.id = m.media_id \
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
LEFT JOIN media_objects mo ON mo.id = m.media_id \
WHERE m.conversation_id = $1 \
  AND m.timeline_epoch = $2 \
  AND m.seq_id >= $3 \
  AND ($4 = 0 OR m.seq_id <= $4) \
ORDER BY m.seq_id ASC \
LIMIT $5";

/// Deterministic 4-branch `min_retained_seq_id` classifier (`database-design.md` §1.5, `ADR-007`).
///
/// Guarantees:
/// 1. Room idle past TTL (`head = 50, min_retained = 51, local = 50`) -> `UpToDate` (0 false alarms).
/// 2. Client caught up right before retained window (`head = 60, min_retained = 51, local = 50`)
///    -> `DeltaAvailable`.
/// 3. Client fell behind retained window (`head = 60, min_retained = 51, local = 49`)
///    -> `SyncGapExpired`.
/// 4. Post-backup restore (`server_epoch != client_epoch || local_last_seq > server_head_seq`)
///    -> `TimelineEpochReset`.
#[must_use]
pub const fn classify_room_sync(
    server_epoch: u32,
    server_head_seq: u64,
    min_retained_seq: u64,
    client_epoch: u32,
    local_last_seq: u64,
) -> proto::SyncDirective {
    if server_epoch != client_epoch || local_last_seq > server_head_seq {
        proto::SyncDirective::TimelineEpochReset
    } else if local_last_seq == server_head_seq {
        proto::SyncDirective::UpToDate
    } else if local_last_seq.saturating_add(1) < min_retained_seq {
        proto::SyncDirective::SyncGapExpired
    } else {
        proto::SyncDirective::DeltaAvailable
    }
}

/// Computes the safety-overlapped edit cursor timestamp (`>= 5000ms` lookback, `BLK-G2-03`).
#[must_use]
pub const fn compute_edit_lookback_ms(last_edit_cursor_ms: i64) -> i64 {
    if last_edit_cursor_ms <= EDIT_CURSOR_LOOKBACK_MS {
        0
    } else {
        last_edit_cursor_ms - EDIT_CURSOR_LOOKBACK_MS
    }
}

/// Normalizes client `inline_delta_threshold` to `1..=MAX_INLINE_DELTA_THRESHOLD`.
#[must_use]
pub const fn normalize_inline_threshold(requested: u32) -> u32 {
    if requested == 0 {
        DEFAULT_INLINE_DELTA_THRESHOLD
    } else if requested > MAX_INLINE_DELTA_THRESHOLD {
        MAX_INLINE_DELTA_THRESHOLD
    } else {
        requested
    }
}

/// Normalizes `FetchDeltaRangeRequest.limit` to `1..=MAX_DELTA_PAGE_LIMIT` (`<= 200`).
#[must_use]
pub const fn normalize_delta_limit(requested: u32) -> u32 {
    if requested == 0 {
        DEFAULT_DELTA_PAGE_LIMIT
    } else if requested > MAX_DELTA_PAGE_LIMIT {
        MAX_DELTA_PAGE_LIMIT
    } else {
        requested
    }
}

/// Computes unread message count safely within the active `timeline_epoch`.
#[must_use]
pub fn compute_unread_count(
    server_epoch: u32,
    server_head_seq: u64,
    last_read_epoch: u32,
    last_read_seq_id: u64,
) -> u32 {
    let raw = match last_read_epoch.cmp(&server_epoch) {
        Ordering::Equal => server_head_seq.saturating_sub(last_read_seq_id),
        Ordering::Less => server_head_seq,
        Ordering::Greater => 0,
    };
    u32::try_from(raw).unwrap_or(u32::MAX)
}

/// Validated, deduplicated read cursor sorted by `conversation_id ASC` (`MED-G2-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NormalizedReadCursor {
    pub conversation_id: Uuid,
    pub timeline_epoch: u32,
    pub last_read_seq_id: u64,
}

/// Validates, merges duplicates (keeping the most advanced cursor per room), and sorts strictly
/// by `conversation_id ASC` to prevent cross-room AB/BA deadlocks during `BatchReadAck` (`MED-G2-01`).
pub fn prepare_sorted_read_cursors(
    cursors: &[proto::ReadCursor],
) -> Result<Vec<NormalizedReadCursor>, AppError> {
    if cursors.len() > MAX_READ_ACK_CURSORS {
        return Err(AppError::InvalidInput {
            message: format!("BatchReadAck exceeds maximum {MAX_READ_ACK_CURSORS} cursors"),
        });
    }

    let mut by_conv: BTreeMap<Uuid, (u32, u64)> = BTreeMap::new();
    for cursor in cursors {
        let conv_id =
            Uuid::parse_str(&cursor.conversation_id).map_err(|_| AppError::InvalidInput {
                message: "invalid conversation_id in BatchReadAck".to_owned(),
            })?;
        if conv_id.is_nil() || cursor.timeline_epoch == 0 {
            return Err(AppError::InvalidInput {
                message: "ReadCursor requires non-nil conversation_id and timeline_epoch >= 1"
                    .to_owned(),
            });
        }
        let candidate = (cursor.timeline_epoch, cursor.last_read_seq_id);
        by_conv
            .entry(conv_id)
            .and_modify(|existing| {
                if candidate > *existing {
                    *existing = candidate;
                }
            })
            .or_insert(candidate);
    }

    // `BTreeMap<Uuid, _>` iterates strictly in ascending `conversation_id ASC` order.
    Ok(by_conv
        .into_iter()
        .map(
            |(conversation_id, (timeline_epoch, last_read_seq_id))| NormalizedReadCursor {
                conversation_id,
                timeline_epoch,
                last_read_seq_id,
            },
        )
        .collect())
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

/// Converts a database [`StoredMessageRow`] into a wire [`proto::MessageItem`].
pub fn stored_row_to_proto_message(row: &StoredMessageRow) -> Result<proto::MessageItem, AppError> {
    let kind = MessageKind::from_db_str(&row.msg_type)?;
    let timeline_epoch = u32::try_from(row.timeline_epoch).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
    })?;
    let seq_id = u64::try_from(row.seq_id)
        .map_err(|_| AppError::Internal(Box::new(std::io::Error::other("negative seq_id"))))?;

    let is_revoked = row.revoked_at.is_some();
    let media = if is_revoked {
        None
    } else {
        row.media_id.map(|media_id| proto::MediaMetadata {
            media_id: media_id.to_string(),
            file_name: row.media_file_name.clone().unwrap_or_default(),
            mime_type: row.media_mime_type.clone().unwrap_or_default(),
            size_bytes: row
                .media_size_bytes
                .and_then(|v| u64::try_from(v).ok())
                .unwrap_or(0),
            width: row
                .media_width
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0),
            height: row
                .media_height
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0),
            has_thumbnail: row.media_has_thumbnail.unwrap_or(false),
        })
    };

    let system_event = if kind == MessageKind::SystemGroup {
        parse_system_event(row, timeline_epoch, seq_id)
    } else {
        None
    };

    Ok(proto::MessageItem {
        server_msg_id: row.server_msg_id.to_string(),
        client_msg_id: row.client_msg_id.to_string(),
        conversation_id: row.conversation_id.to_string(),
        timeline_epoch,
        seq_id,
        sender_id: row.sender_id.to_string(),
        msg_type: kind.to_proto() as i32,
        body_text: if is_revoked {
            String::new()
        } else {
            row.body_text.clone().unwrap_or_default()
        },
        media,
        reply_to_msg_id: row
            .reply_to_msg_id
            .map_or_else(String::new, |id| id.to_string()),
        created_at_ms: row.created_at.timestamp_millis(),
        edited_at_ms: row.edited_at.map_or(0, |ts| ts.timestamp_millis()),
        revoked_at_ms: row.revoked_at.map_or(0, |ts| ts.timestamp_millis()),
        e2ee_ciphertext: Vec::new(),
        system_event,
    })
}

fn parse_system_event(
    row: &StoredMessageRow,
    timeline_epoch: u32,
    seq_id: u64,
) -> Option<proto::ConversationEvent> {
    let parsed: serde_json::Value = serde_json::from_str(&row.metadata_json).ok()?;
    let event_kind = parsed.get("event_kind")?.as_str()?.to_owned();
    let actor_user_id = parsed
        .get("actor_user_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let target_user_id = parsed
        .get("target_user_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let new_title = parsed
        .get("new_title")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let new_role = match parsed.get("new_role").and_then(serde_json::Value::as_str) {
        Some("OWNER") => proto::MemberRole::Owner as i32,
        Some("ADMIN") => proto::MemberRole::Admin as i32,
        Some("MEMBER") => proto::MemberRole::Member as i32,
        _ => proto::MemberRole::Unspecified as i32,
    };
    Some(proto::ConversationEvent {
        conversation_id: row.conversation_id.to_string(),
        event_kind,
        actor_user_id,
        target_user_id,
        new_role,
        new_title,
        timeline_epoch,
        seq_id,
    })
}

fn stored_tombstone_to_proto(
    row: &StoredTombstoneRow,
) -> Result<proto::RevocationTombstone, AppError> {
    let timeline_epoch = u32::try_from(row.timeline_epoch).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
    })?;
    let seq_id = u64::try_from(row.seq_id)
        .map_err(|_| AppError::Internal(Box::new(std::io::Error::other("negative seq_id"))))?;
    let tombstone_id = u64::try_from(row.id).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other("negative tombstone id")))
    })?;
    Ok(proto::RevocationTombstone {
        conversation_id: row.conversation_id.to_string(),
        server_msg_id: row.server_msg_id.to_string(),
        timeline_epoch,
        seq_id,
        revoked_by: row.revoked_by.map_or_else(String::new, |id| id.to_string()),
        revoked_at_ms: row.revoked_at.timestamp_millis(),
        tombstone_id,
    })
}

/// Persistence boundary for [`WatermarkSyncService`].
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
            let epoch_i32 =
                i32::try_from(target.timeline_epoch).map_err(|_| AppError::InvalidInput {
                    message: "timeline_epoch overflow".to_owned(),
                })?;
            let seq_i64 =
                i64::try_from(target.local_last_seq).map_err(|_| AppError::InvalidInput {
                    message: "local_last_seq overflow".to_owned(),
                })?;
            epochs.push(epoch_i32);
            last_seqs.push(seq_i64);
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
            let epoch_i32 =
                i32::try_from(cursor.timeline_epoch).map_err(|_| AppError::InvalidInput {
                    message: "timeline_epoch overflow".to_owned(),
                })?;
            let seq_i64 =
                i64::try_from(cursor.last_read_seq_id).map_err(|_| AppError::InvalidInput {
                    message: "last_read_seq_id overflow".to_owned(),
                })?;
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
        let epoch_i32 = i32::try_from(timeline_epoch).map_err(|_| AppError::InvalidInput {
            message: "timeline_epoch overflow".to_owned(),
        })?;
        let from_i64 = i64::try_from(from_seq_inclusive).map_err(|_| AppError::InvalidInput {
            message: "from_seq_inclusive overflow".to_owned(),
        })?;
        let to_i64 = i64::try_from(to_seq_inclusive).map_err(|_| AppError::InvalidInput {
            message: "to_seq_inclusive overflow".to_owned(),
        })?;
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

/// Core Batched Watermark Sync, `BatchReadAck`, and `FetchDeltaRange` service.
#[derive(Debug)]
pub struct WatermarkSyncService<S: WatermarkStore> {
    store: S,
    clock: Arc<dyn Clock>,
}

impl WatermarkSyncService<PgWatermarkStore> {
    /// Convenience constructor backed by `PgPool` and [`SystemClock`].
    #[must_use]
    pub fn from_pool(pool: PgPool) -> Self {
        Self::new(PgWatermarkStore::new(pool), Arc::new(SystemClock))
    }
}

impl<S: WatermarkStore> WatermarkSyncService<S> {
    /// Creates a watermark sync service with an explicit store and injectable [`Clock`].
    #[must_use]
    pub fn new(store: S, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock }
    }

    /// Evaluates a single batched [`proto::SyncWatermarksRequest`] (up to 500 rooms).
    pub async fn sync_watermarks(
        &self,
        user_id: Uuid,
        req: &proto::SyncWatermarksRequest,
    ) -> Result<proto::SyncWatermarksResponse, AppError> {
        if req.rooms.len() > MAX_WATERMARK_ROOMS {
            return Err(AppError::InvalidInput {
                message: format!(
                    "SyncWatermarksRequest exceeds maximum {MAX_WATERMARK_ROOMS} rooms"
                ),
            });
        }

        let client_rooms = parse_client_watermarks(&req.rooms)?;
        let inline_threshold = normalize_inline_threshold(req.inline_delta_threshold);

        // 1. Single batched query for all conversations of `user_id` (already ordered by activity).
        let server_convs = self.store.fetch_user_conversations(user_id).await?;
        let server_by_id: HashMap<Uuid, &UserConversationState> = server_convs
            .iter()
            .map(|row| (row.conversation_id, row))
            .collect();
        let active_conv_ids: Vec<Uuid> =
            server_convs.iter().map(|row| row.conversation_id).collect();

        // 2. Compute `discovered_conversation_ids` and `removed_conversation_ids` (`HRK-G2-02`).
        let client_id_set: HashSet<Uuid> = client_rooms.iter().map(|r| r.0).collect();
        let discovered_conversation_ids: Vec<String> = server_convs
            .iter()
            .filter(|row| !client_id_set.contains(&row.conversation_id))
            .map(|row| row.conversation_id.to_string())
            .collect();
        let mut removed_ids: Vec<Uuid> = client_rooms
            .iter()
            .filter(|(conv_id, _, _)| !server_by_id.contains_key(conv_id))
            .map(|(conv_id, _, _)| *conv_id)
            .collect();
        removed_ids.sort_unstable();
        removed_ids.dedup();
        let removed_conversation_ids: Vec<String> =
            removed_ids.into_iter().map(|id| id.to_string()).collect();

        // 3. Classify each still-active room requested by client and pick <= 10 hottest rooms
        //    for the single `JOIN LATERAL` inline delta query (`MED-G2-03`).
        let evaluated = evaluate_requested_rooms(&client_rooms, &server_by_id)?;
        let lateral_targets = select_hottest_lateral_targets(&evaluated, &server_by_id);
        let inline_rows = if lateral_targets.is_empty() {
            Vec::new()
        } else {
            self.store
                .fetch_inline_messages_lateral(&lateral_targets, inline_threshold)
                .await?
        };
        let mut inline_by_conv = group_messages_by_conv(&inline_rows)?;
        let lateral_set: HashSet<Uuid> = lateral_targets
            .iter()
            .map(|target| target.conversation_id)
            .collect();

        // 4. Fetch monotonic tombstones (`last_tombstone_id`, `HRK-G2-02`) and offline edits
        //    (`last_edit_cursor_ms - 5000ms`, `BLK-G2-03`).
        let tombstone_rows = self
            .store
            .fetch_tombstones_since(&active_conv_ids, req.last_tombstone_id)
            .await?;
        let tombstones: Vec<proto::RevocationTombstone> = tombstone_rows
            .iter()
            .map(stored_tombstone_to_proto)
            .collect::<Result<Vec<_>, _>>()?;
        let server_tombstone_id = tombstones.last().map_or(req.last_tombstone_id, |t| {
            t.tombstone_id.max(req.last_tombstone_id)
        });

        let lookback_ms = compute_edit_lookback_ms(req.last_edit_cursor_ms);
        let edit_since_utc = Utc
            .timestamp_millis_opt(lookback_ms)
            .single()
            .unwrap_or(DateTime::UNIX_EPOCH);
        let edited_rows = self
            .store
            .fetch_edited_messages_since(&active_conv_ids, edit_since_utc)
            .await?;
        let edited_messages: Vec<proto::MessageItem> = edited_rows
            .iter()
            .map(stored_row_to_proto_message)
            .collect::<Result<Vec<_>, _>>()?;
        let max_edited_ms = edited_messages
            .iter()
            .map(|m| m.edited_at_ms)
            .max()
            .unwrap_or(0);
        let server_edit_cursor_ms = self.clock.now_unix_millis().max(max_edited_ms);

        // 5. Assemble final `RoomSyncStatus` items and emit gap/epoch counters.
        let statuses = build_room_statuses(&evaluated, &mut inline_by_conv, &lateral_set);

        debug!(
            service = "sync-engine",
            user_id = %user_id,
            requested_rooms = client_rooms.len(),
            inline_rooms = lateral_targets.len(),
            tombstones = tombstones.len(),
            edited = edited_messages.len(),
            removed = removed_conversation_ids.len(),
            "completed batched watermark sync"
        );

        Ok(proto::SyncWatermarksResponse {
            statuses,
            tombstones,
            server_tombstone_id,
            discovered_conversation_ids,
            removed_conversation_ids,
            edited_messages,
            server_edit_cursor_ms,
        })
    }

    /// Processes [`proto::BatchReadAck`] by sorting `conversation_id ASC` before DB `UPDATE`
    /// to eliminate cross-room deadlocks (`MED-G2-01`).
    pub async fn batch_read_ack(
        &self,
        user_id: Uuid,
        req: &proto::BatchReadAck,
    ) -> Result<u64, AppError> {
        let sorted = prepare_sorted_read_cursors(&req.cursors)?;
        if sorted.is_empty() {
            return Ok(0);
        }
        self.store.apply_sorted_read_acks(user_id, &sorted).await
    }

    /// Fetches a paginated batch (`<= 200` messages) for gap-fill or snapshot recovery.
    pub async fn fetch_delta_range(
        &self,
        user_id: Uuid,
        req: &proto::FetchDeltaRangeRequest,
    ) -> Result<proto::DeltaBatch, AppError> {
        let conversation_id =
            Uuid::parse_str(&req.conversation_id).map_err(|_| AppError::InvalidInput {
                message: "invalid conversation_id in FetchDeltaRangeRequest".to_owned(),
            })?;
        if conversation_id.is_nil() || req.timeline_epoch == 0 {
            return Err(AppError::InvalidInput {
                message:
                    "FetchDeltaRangeRequest requires valid conversation_id and timeline_epoch >= 1"
                        .to_owned(),
            });
        }
        if req.to_seq_inclusive > 0 && req.to_seq_inclusive < req.from_seq_inclusive {
            return Err(AppError::InvalidInput {
                message: "to_seq_inclusive must be 0 or >= from_seq_inclusive".to_owned(),
            });
        }
        if !self
            .store
            .is_conversation_member(conversation_id, user_id)
            .await?
        {
            return Err(AppError::Forbidden);
        }

        let limit = normalize_delta_limit(req.limit);
        let rows = self
            .store
            .fetch_delta_range_rows(
                conversation_id,
                req.timeline_epoch,
                req.from_seq_inclusive,
                req.to_seq_inclusive,
                limit.saturating_add(1),
            )
            .await?;

        let limit_usize = usize::try_from(limit).unwrap_or(MAX_DELTA_PAGE_LIMIT as usize);
        let has_more = rows.len() > limit_usize;
        let page_rows = rows.iter().take(limit_usize);
        let messages: Vec<proto::MessageItem> = page_rows
            .map(stored_row_to_proto_message)
            .collect::<Result<Vec<_>, _>>()?;
        let next_from_seq = messages
            .last()
            .map_or(req.from_seq_inclusive, |m| m.seq_id.saturating_add(1));

        Ok(proto::DeltaBatch {
            conversation_id: conversation_id.to_string(),
            timeline_epoch: req.timeline_epoch,
            messages,
            next_from_seq,
            has_more,
        })
    }
}

struct EvaluatedRoom {
    conversation_id: Uuid,
    directive: proto::SyncDirective,
    server_epoch: u32,
    server_head_seq: u64,
    min_retained_seq: u64,
    last_read_seq_id: u64,
    unread_count: u32,
    local_last_seq: u64,
}

fn parse_client_watermarks(
    rooms: &[proto::RoomWatermark],
) -> Result<Vec<(Uuid, u32, u64)>, AppError> {
    let mut parsed = Vec::with_capacity(rooms.len());
    let mut seen = HashSet::with_capacity(rooms.len());
    for room in rooms {
        let conv_id =
            Uuid::parse_str(&room.conversation_id).map_err(|_| AppError::InvalidInput {
                message: "invalid conversation_id in SyncWatermarksRequest".to_owned(),
            })?;
        if conv_id.is_nil() {
            return Err(AppError::InvalidInput {
                message: "nil conversation_id in SyncWatermarksRequest".to_owned(),
            });
        }
        if seen.insert(conv_id) {
            parsed.push((conv_id, room.client_epoch, room.local_last_seq));
        }
    }
    Ok(parsed)
}

fn evaluate_requested_rooms(
    client_rooms: &[(Uuid, u32, u64)],
    server_by_id: &HashMap<Uuid, &UserConversationState>,
) -> Result<Vec<EvaluatedRoom>, AppError> {
    let mut out = Vec::with_capacity(client_rooms.len());
    for &(conv_id, client_epoch, local_last_seq) in client_rooms {
        let Some(server) = server_by_id.get(&conv_id) else {
            continue;
        };
        let server_epoch = u32::try_from(server.timeline_epoch).map_err(|_| {
            AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
        })?;
        let server_head_seq = u64::try_from(server.head_seq_id).map_err(|_| {
            AppError::Internal(Box::new(std::io::Error::other("negative head_seq_id")))
        })?;
        let min_retained_seq = u64::try_from(server.min_retained_seq_id).map_err(|_| {
            AppError::Internal(Box::new(std::io::Error::other(
                "negative min_retained_seq_id",
            )))
        })?;
        let last_read_epoch = u32::try_from(server.last_read_epoch).unwrap_or(1);
        let last_read_seq_id = u64::try_from(server.last_read_seq_id).unwrap_or(0);

        let directive = classify_room_sync(
            server_epoch,
            server_head_seq,
            min_retained_seq,
            client_epoch,
            local_last_seq,
        );
        match directive {
            proto::SyncDirective::SyncGapExpired => {
                metrics::counter!("sync_gap_expired_total").increment(1);
            }
            proto::SyncDirective::TimelineEpochReset => {
                metrics::counter!("timeline_epoch_reset_total").increment(1);
            }
            _ => {}
        }

        let unread_count = compute_unread_count(
            server_epoch,
            server_head_seq,
            last_read_epoch,
            last_read_seq_id,
        );

        out.push(EvaluatedRoom {
            conversation_id: conv_id,
            directive,
            server_epoch,
            server_head_seq,
            min_retained_seq,
            last_read_seq_id,
            unread_count,
            local_last_seq,
        });
    }
    Ok(out)
}

fn select_hottest_lateral_targets(
    evaluated: &[EvaluatedRoom],
    server_by_id: &HashMap<Uuid, &UserConversationState>,
) -> Vec<LateralInlineTarget> {
    let mut candidates: Vec<(Option<DateTime<Utc>>, LateralInlineTarget)> = evaluated
        .iter()
        .filter(|room| room.directive == proto::SyncDirective::DeltaAvailable)
        .map(|room| {
            let last_msg = server_by_id
                .get(&room.conversation_id)
                .and_then(|state| state.last_message_at);
            (
                last_msg,
                LateralInlineTarget {
                    conversation_id: room.conversation_id,
                    timeline_epoch: room.server_epoch,
                    local_last_seq: room.local_last_seq,
                },
            )
        })
        .collect();

    // Sort by most recent activity DESC, then deterministic conversation_id ASC, cap at 10 (`MED-G2-03`).
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.conversation_id.cmp(&b.1.conversation_id))
    });
    candidates
        .into_iter()
        .take(MAX_INLINE_HOT_ROOMS)
        .map(|(_, target)| target)
        .collect()
}

fn group_messages_by_conv(
    rows: &[StoredMessageRow],
) -> Result<HashMap<Uuid, Vec<proto::MessageItem>>, AppError> {
    let mut grouped: HashMap<Uuid, Vec<proto::MessageItem>> = HashMap::new();
    for row in rows {
        let item = stored_row_to_proto_message(row)?;
        grouped.entry(row.conversation_id).or_default().push(item);
    }
    Ok(grouped)
}

fn build_room_statuses(
    evaluated: &[EvaluatedRoom],
    inline_by_conv: &mut HashMap<Uuid, Vec<proto::MessageItem>>,
    lateral_set: &HashSet<Uuid>,
) -> Vec<proto::RoomSyncStatus> {
    evaluated
        .iter()
        .map(|room| {
            let inline_messages = inline_by_conv
                .remove(&room.conversation_id)
                .unwrap_or_default();
            let has_more_delta = match room.directive {
                proto::SyncDirective::UpToDate | proto::SyncDirective::Unspecified => false,
                proto::SyncDirective::DeltaAvailable => {
                    if lateral_set.contains(&room.conversation_id) {
                        inline_messages
                            .last()
                            .is_none_or(|last| last.seq_id < room.server_head_seq)
                    } else {
                        true
                    }
                }
                proto::SyncDirective::SyncGapExpired | proto::SyncDirective::TimelineEpochReset => {
                    room.server_head_seq >= room.min_retained_seq
                }
            };
            proto::RoomSyncStatus {
                conversation_id: room.conversation_id.to_string(),
                directive: room.directive as i32,
                server_epoch: room.server_epoch,
                server_head_seq: room.server_head_seq,
                min_retained_seq: room.min_retained_seq,
                last_read_seq_id: room.last_read_seq_id,
                unread_count: room.unread_count,
                inline_messages,
                has_more_delta,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use chat_common::clock::FixedClock;
    use chat_common::error::AppError;
    use chat_proto::v1 as proto;
    use chrono::{DateTime, Duration, TimeZone, Utc};
    use tokio::sync::Mutex;
    use uuid::Uuid;

    use super::{
        EDIT_CURSOR_LOOKBACK_MS, LateralInlineTarget, MAX_DELTA_PAGE_LIMIT, MAX_INLINE_HOT_ROOMS,
        MAX_WATERMARK_ROOMS, NormalizedReadCursor, SQL_FETCH_EDITED_MESSAGES_SINCE,
        SQL_FETCH_INLINE_MESSAGES_LATERAL, SQL_FETCH_TOMBSTONES_SINCE,
        SQL_UPDATE_MEMBER_READ_CURSOR, StoredMessageRow, StoredTombstoneRow, UserConversationState,
        WatermarkStore, WatermarkSyncService, classify_room_sync, compute_edit_lookback_ms,
        normalize_delta_limit, prepare_sorted_read_cursors,
    };

    #[derive(Debug, Default)]
    struct MockWatermarkStore {
        conversations: Vec<UserConversationState>,
        messages: Vec<StoredMessageRow>,
        tombstones: Vec<StoredTombstoneRow>,
        lateral_calls: AtomicUsize,
        last_lateral_target_count: Mutex<usize>,
        last_lateral_target_ids: Mutex<Vec<Uuid>>,
        last_edit_since_ms: Mutex<Option<i64>>,
        recorded_read_acks: Mutex<Vec<NormalizedReadCursor>>,
    }

    #[async_trait]
    impl WatermarkStore for Arc<MockWatermarkStore> {
        async fn fetch_user_conversations(
            &self,
            _user_id: Uuid,
        ) -> Result<Vec<UserConversationState>, AppError> {
            Ok(self.conversations.clone())
        }

        async fn fetch_inline_messages_lateral(
            &self,
            targets: &[LateralInlineTarget],
            per_room_limit: u32,
        ) -> Result<Vec<StoredMessageRow>, AppError> {
            self.lateral_calls.fetch_add(1, Ordering::SeqCst);
            *self.last_lateral_target_count.lock().await = targets.len();
            *self.last_lateral_target_ids.lock().await =
                targets.iter().map(|t| t.conversation_id).collect();

            let mut result = Vec::new();
            let limit = usize::try_from(per_room_limit).unwrap();
            for target in targets {
                let mut room_msgs: Vec<StoredMessageRow> = self
                    .messages
                    .iter()
                    .filter(|m| {
                        m.conversation_id == target.conversation_id
                            && u32::try_from(m.timeline_epoch).unwrap() == target.timeline_epoch
                            && u64::try_from(m.seq_id).unwrap() > target.local_last_seq
                    })
                    .cloned()
                    .collect();
                room_msgs.sort_by_key(|m| m.seq_id);
                room_msgs.truncate(limit);
                result.extend(room_msgs);
            }
            Ok(result)
        }

        async fn fetch_tombstones_since(
            &self,
            conversation_ids: &[Uuid],
            last_tombstone_id: u64,
        ) -> Result<Vec<StoredTombstoneRow>, AppError> {
            let mut rows: Vec<StoredTombstoneRow> = self
                .tombstones
                .iter()
                .filter(|t| {
                    conversation_ids.contains(&t.conversation_id)
                        && u64::try_from(t.id).unwrap() > last_tombstone_id
                })
                .cloned()
                .collect();
            rows.sort_by_key(|t| t.id);
            Ok(rows)
        }

        async fn fetch_edited_messages_since(
            &self,
            conversation_ids: &[Uuid],
            since_utc: DateTime<Utc>,
        ) -> Result<Vec<StoredMessageRow>, AppError> {
            *self.last_edit_since_ms.lock().await = Some(since_utc.timestamp_millis());
            let mut rows: Vec<StoredMessageRow> = self
                .messages
                .iter()
                .filter(|m| {
                    conversation_ids.contains(&m.conversation_id)
                        && m.revoked_at.is_none()
                        && m.edited_at.is_some_and(|edited| edited >= since_utc)
                })
                .cloned()
                .collect();
            rows.sort_by_key(|m| (m.edited_at, m.seq_id));
            Ok(rows)
        }

        async fn apply_sorted_read_acks(
            &self,
            _user_id: Uuid,
            sorted_cursors: &[NormalizedReadCursor],
        ) -> Result<u64, AppError> {
            *self.recorded_read_acks.lock().await = sorted_cursors.to_vec();
            Ok(u64::try_from(sorted_cursors.len()).unwrap())
        }

        async fn is_conversation_member(
            &self,
            conversation_id: Uuid,
            _user_id: Uuid,
        ) -> Result<bool, AppError> {
            Ok(self
                .conversations
                .iter()
                .any(|c| c.conversation_id == conversation_id))
        }

        async fn fetch_delta_range_rows(
            &self,
            conversation_id: Uuid,
            timeline_epoch: u32,
            from_seq_inclusive: u64,
            to_seq_inclusive: u64,
            limit_plus_one: u32,
        ) -> Result<Vec<StoredMessageRow>, AppError> {
            let mut rows: Vec<StoredMessageRow> = self
                .messages
                .iter()
                .filter(|m| {
                    let seq = u64::try_from(m.seq_id).unwrap();
                    m.conversation_id == conversation_id
                        && u32::try_from(m.timeline_epoch).unwrap() == timeline_epoch
                        && seq >= from_seq_inclusive
                        && (to_seq_inclusive == 0 || seq <= to_seq_inclusive)
                })
                .cloned()
                .collect();
            rows.sort_by_key(|m| m.seq_id);
            rows.truncate(usize::try_from(limit_plus_one).unwrap());
            Ok(rows)
        }
    }

    fn make_message_row(
        conv_id: Uuid,
        epoch: i32,
        seq_id: i64,
        created_at: DateTime<Utc>,
        edited_at: Option<DateTime<Utc>>,
    ) -> StoredMessageRow {
        StoredMessageRow {
            server_msg_id: Uuid::now_v7(),
            client_msg_id: Uuid::now_v7(),
            conversation_id: conv_id,
            timeline_epoch: epoch,
            seq_id,
            sender_id: Uuid::now_v7(),
            msg_type: "TEXT".to_owned(),
            body_text: Some(format!("msg-{seq_id}")),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
            created_at,
            edited_at,
            revoked_at: None,
            media_file_name: None,
            media_mime_type: None,
            media_size_bytes: None,
            media_width: None,
            media_height: None,
            media_has_thumbnail: None,
        }
    }

    #[test]
    fn classify_room_sync_proves_all_four_min_retained_seq_branches_zero_false_alarms() {
        // Branch 1: Room idle > 30 days (all partitions dropped -> min_retained = head + 1 = 51)
        assert_eq!(
            classify_room_sync(1, 50, 51, 1, 50),
            proto::SyncDirective::UpToDate
        );
        // Brand new empty room (head = 0, min_retained = 1, local = 0)
        assert_eq!(
            classify_room_sync(1, 0, 1, 1, 0),
            proto::SyncDirective::UpToDate
        );

        // Branch 2: Client caught up right before retained window (local = 50, min_retained = 51, head = 60)
        assert_eq!(
            classify_room_sync(1, 60, 51, 1, 50),
            proto::SyncDirective::DeltaAvailable
        );

        // Branch 3: Client lagged past TTL (local = 49 -> local + 1 = 50 < 51, message 50 expired)
        assert_eq!(
            classify_room_sync(1, 60, 51, 1, 49),
            proto::SyncDirective::SyncGapExpired
        );

        // Branch 4a: Backup restore bumped timeline_epoch (server_epoch = 2 > client_epoch = 1)
        assert_eq!(
            classify_room_sync(2, 50, 51, 1, 50),
            proto::SyncDirective::TimelineEpochReset
        );
        // Branch 4b: Backup restore rolled back head_seq_id below client's local_last_seq
        assert_eq!(
            classify_room_sync(1, 45, 1, 1, 50),
            proto::SyncDirective::TimelineEpochReset
        );
    }

    #[tokio::test]
    async fn sync_watermarks_caps_join_lateral_to_10_hottest_rooms_in_single_query() {
        // Arrange: 15 active DeltaAvailable rooms with distinct `last_message_at` timestamps
        let base_ts = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let mut conversations = Vec::new();
        let mut messages = Vec::new();
        let mut client_rooms = Vec::new();
        let mut expected_top_10 = Vec::new();

        for idx in 0..15_i64 {
            let conv_id = Uuid::from_u128(100 + u128::try_from(idx).unwrap());
            let ts = base_ts + Duration::minutes(idx);
            conversations.push(UserConversationState {
                conversation_id: conv_id,
                head_seq_id: 5,
                min_retained_seq_id: 1,
                timeline_epoch: 1,
                last_message_at: Some(ts),
                last_read_seq_id: 2,
                last_read_epoch: 1,
            });
            for seq in 3..=5 {
                messages.push(make_message_row(conv_id, 1, seq, ts, None));
            }
            client_rooms.push(proto::RoomWatermark {
                conversation_id: conv_id.to_string(),
                client_epoch: 1,
                local_last_seq: 2,
            });
            if idx >= 5 {
                expected_top_10.push(conv_id);
            }
        }
        expected_top_10.reverse(); // idx 14 down to 5 are the 10 hottest rooms

        let store = Arc::new(MockWatermarkStore {
            conversations,
            messages,
            ..MockWatermarkStore::default()
        });
        let service = WatermarkSyncService::new(
            Arc::clone(&store),
            Arc::new(FixedClock::new(base_ts + Duration::hours(1))),
        );

        // Act
        let resp = service
            .sync_watermarks(
                Uuid::now_v7(),
                &proto::SyncWatermarksRequest {
                    rooms: client_rooms,
                    last_tombstone_id: 0,
                    inline_delta_threshold: 20,
                    last_edit_cursor_ms: 0,
                },
            )
            .await
            .unwrap();

        // Assert: exactly 1 LATERAL query capped at 10 hottest rooms; cold rooms set `has_more_delta = true`
        assert_eq!(store.lateral_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            *store.last_lateral_target_count.lock().await,
            MAX_INLINE_HOT_ROOMS
        );
        assert_eq!(*store.last_lateral_target_ids.lock().await, expected_top_10);
        assert_eq!(resp.statuses.len(), 15);
        let inlined_rooms = resp
            .statuses
            .iter()
            .filter(|s| !s.inline_messages.is_empty())
            .count();
        let deferred_rooms = resp
            .statuses
            .iter()
            .filter(|s| s.inline_messages.is_empty() && s.has_more_delta)
            .count();
        assert_eq!(inlined_rooms, 10);
        assert_eq!(deferred_rooms, 5);
    }

    fn make_conv_state(
        conv_id: Uuid,
        head_seq_id: i64,
        min_retained_seq_id: i64,
        last_message_at: DateTime<Utc>,
        last_read_seq_id: i64,
    ) -> UserConversationState {
        UserConversationState {
            conversation_id: conv_id,
            head_seq_id,
            min_retained_seq_id,
            timeline_epoch: 1,
            last_message_at: Some(last_message_at),
            last_read_seq_id,
            last_read_epoch: 1,
        }
    }

    fn make_tombstone_row(
        id: i64,
        conv_id: Uuid,
        seq_id: i64,
        revoked_at: DateTime<Utc>,
    ) -> StoredTombstoneRow {
        StoredTombstoneRow {
            id,
            conversation_id: conv_id,
            server_msg_id: Uuid::now_v7(),
            timeline_epoch: 1,
            seq_id,
            revoked_by: Some(Uuid::now_v7()),
            revoked_at,
        }
    }

    #[tokio::test]
    async fn sync_watermarks_returns_edit_lookback_5s_tombstones_discovered_and_removed_rooms() {
        // Arrange
        let now = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 10).unwrap();
        let client_edit_cursor_ms = now.timestamp_millis();
        let conv_kept = Uuid::from_u128(1);
        let conv_discovered = Uuid::from_u128(2);
        let conv_removed = Uuid::from_u128(3);

        let store = Arc::new(MockWatermarkStore {
            conversations: vec![
                // Idle past TTL (`min_retained = head + 1`) -> must remain UP_TO_DATE!
                make_conv_state(conv_kept, 20, 21, now - Duration::days(35), 20),
                make_conv_state(conv_discovered, 3, 1, now, 0),
            ],
            messages: vec![
                // Edit within 5000ms lookback window vs edit outside lookback window.
                make_message_row(
                    conv_kept,
                    1,
                    18,
                    now - Duration::hours(2),
                    Some(now - Duration::seconds(4)),
                ),
                make_message_row(
                    conv_kept,
                    1,
                    17,
                    now - Duration::hours(3),
                    Some(now - Duration::seconds(10)),
                ),
            ],
            tombstones: vec![
                make_tombstone_row(40, conv_kept, 10, now - Duration::minutes(5)),
                make_tombstone_row(45, conv_kept, 12, now - Duration::seconds(2)),
            ],
            ..MockWatermarkStore::default()
        });
        let service = WatermarkSyncService::new(Arc::clone(&store), Arc::new(FixedClock::new(now)));

        // Act
        let resp = service
            .sync_watermarks(
                Uuid::now_v7(),
                &proto::SyncWatermarksRequest {
                    rooms: vec![
                        proto::RoomWatermark {
                            conversation_id: conv_kept.to_string(),
                            client_epoch: 1,
                            local_last_seq: 20,
                        },
                        proto::RoomWatermark {
                            conversation_id: conv_removed.to_string(),
                            client_epoch: 1,
                            local_last_seq: 9,
                        },
                    ],
                    last_tombstone_id: 40,
                    inline_delta_threshold: 20,
                    last_edit_cursor_ms: client_edit_cursor_ms,
                },
            )
            .await
            .unwrap();

        // Assert
        assert_eq!(resp.statuses.len(), 1);
        assert_eq!(
            resp.statuses[0].directive,
            proto::SyncDirective::UpToDate as i32
        );
        assert_eq!(
            resp.discovered_conversation_ids,
            vec![conv_discovered.to_string()]
        );
        assert_eq!(
            resp.removed_conversation_ids,
            vec![conv_removed.to_string()]
        );
        assert_eq!(resp.tombstones.len(), 1);
        assert_eq!(resp.tombstones[0].tombstone_id, 45);
        assert_eq!(resp.server_tombstone_id, 45);
        assert_eq!(
            *store.last_edit_since_ms.lock().await,
            Some(client_edit_cursor_ms - EDIT_CURSOR_LOOKBACK_MS)
        );
        assert_eq!(resp.edited_messages.len(), 1);
        assert_eq!(resp.edited_messages[0].seq_id, 18);
        assert!(resp.server_edit_cursor_ms >= client_edit_cursor_ms);
    }

    #[tokio::test]
    async fn sync_watermarks_rejects_requests_exceeding_500_rooms() {
        // Arrange
        let store = Arc::new(MockWatermarkStore::default());
        let service = WatermarkSyncService::new(
            store,
            Arc::new(FixedClock::new(
                Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap(),
            )),
        );
        let rooms = (0..=MAX_WATERMARK_ROOMS)
            .map(|i| proto::RoomWatermark {
                conversation_id: Uuid::from_u128(u128::try_from(i + 1).unwrap()).to_string(),
                client_epoch: 1,
                local_last_seq: 0,
            })
            .collect();

        // Act
        let err = service
            .sync_watermarks(
                Uuid::now_v7(),
                &proto::SyncWatermarksRequest {
                    rooms,
                    last_tombstone_id: 0,
                    inline_delta_threshold: 20,
                    last_edit_cursor_ms: 0,
                },
            )
            .await
            .unwrap_err();

        // Assert
        assert!(matches!(err, AppError::InvalidInput { .. }));
    }

    #[tokio::test]
    async fn batch_read_ack_sorts_by_conversation_id_asc_and_merges_duplicates() {
        // Arrange: unsorted conversation IDs with duplicate room having older & newer cursors
        let id_c = Uuid::from_u128(300);
        let id_a = Uuid::from_u128(100);
        let id_b = Uuid::from_u128(200);
        let store = Arc::new(MockWatermarkStore::default());
        let service = WatermarkSyncService::new(
            Arc::clone(&store),
            Arc::new(FixedClock::new(
                Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap(),
            )),
        );
        let req = proto::BatchReadAck {
            cursors: vec![
                proto::ReadCursor {
                    conversation_id: id_c.to_string(),
                    timeline_epoch: 1,
                    last_read_seq_id: 10,
                },
                proto::ReadCursor {
                    conversation_id: id_a.to_string(),
                    timeline_epoch: 1,
                    last_read_seq_id: 5,
                },
                proto::ReadCursor {
                    conversation_id: id_b.to_string(),
                    timeline_epoch: 1,
                    last_read_seq_id: 7,
                },
                proto::ReadCursor {
                    conversation_id: id_a.to_string(),
                    timeline_epoch: 2,
                    last_read_seq_id: 2, // Higher epoch supersedes (1, 5)
                },
            ],
        };

        // Act
        let updated = service.batch_read_ack(Uuid::now_v7(), &req).await.unwrap();
        let applied = store.recorded_read_acks.lock().await.clone();

        // Assert: strictly sorted `id_a < id_b < id_c` to prevent AB/BA cross-room deadlocks
        assert_eq!(updated, 3);
        assert_eq!(applied.len(), 3);
        assert_eq!(applied[0].conversation_id, id_a);
        assert_eq!(applied[0].timeline_epoch, 2);
        assert_eq!(applied[0].last_read_seq_id, 2);
        assert_eq!(applied[1].conversation_id, id_b);
        assert_eq!(applied[2].conversation_id, id_c);
        assert!(
            applied
                .windows(2)
                .all(|w| w[0].conversation_id < w[1].conversation_id)
        );
    }

    #[tokio::test]
    async fn fetch_delta_range_enforces_200_page_cap_and_membership_rbac() {
        // Arrange: 205 messages in a conversation
        let now = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let conv_id = Uuid::from_u128(500);
        let outsider_conv = Uuid::from_u128(999);
        let messages = (1..=205_i64)
            .map(|seq| make_message_row(conv_id, 1, seq, now, None))
            .collect();
        let store = Arc::new(MockWatermarkStore {
            conversations: vec![UserConversationState {
                conversation_id: conv_id,
                head_seq_id: 205,
                min_retained_seq_id: 1,
                timeline_epoch: 1,
                last_message_at: Some(now),
                last_read_seq_id: 0,
                last_read_epoch: 1,
            }],
            messages,
            ..MockWatermarkStore::default()
        });
        let service = WatermarkSyncService::new(store, Arc::new(FixedClock::new(now)));

        // Act: request limit=500 (must clamp to 200) and test non-member rejection
        let page_1 = service
            .fetch_delta_range(
                Uuid::now_v7(),
                &proto::FetchDeltaRangeRequest {
                    conversation_id: conv_id.to_string(),
                    timeline_epoch: 1,
                    from_seq_inclusive: 1,
                    to_seq_inclusive: 0,
                    limit: 500,
                },
            )
            .await
            .unwrap();
        let page_2 = service
            .fetch_delta_range(
                Uuid::now_v7(),
                &proto::FetchDeltaRangeRequest {
                    conversation_id: conv_id.to_string(),
                    timeline_epoch: 1,
                    from_seq_inclusive: page_1.next_from_seq,
                    to_seq_inclusive: 0,
                    limit: 200,
                },
            )
            .await
            .unwrap();
        let forbidden = service
            .fetch_delta_range(
                Uuid::now_v7(),
                &proto::FetchDeltaRangeRequest {
                    conversation_id: outsider_conv.to_string(),
                    timeline_epoch: 1,
                    from_seq_inclusive: 1,
                    to_seq_inclusive: 0,
                    limit: 50,
                },
            )
            .await
            .unwrap_err();

        // Assert
        assert_eq!(page_1.messages.len(), MAX_DELTA_PAGE_LIMIT as usize);
        assert!(page_1.has_more);
        assert_eq!(page_1.next_from_seq, 201);
        assert_eq!(page_2.messages.len(), 5);
        assert!(!page_2.has_more);
        assert_eq!(page_2.next_from_seq, 206);
        assert!(matches!(forbidden, AppError::Forbidden));
    }

    #[test]
    fn helpers_and_sql_contracts_match_design_spec() {
        assert_eq!(compute_edit_lookback_ms(10_000), 5_000);
        assert_eq!(compute_edit_lookback_ms(4_999), 0);
        assert_eq!(compute_edit_lookback_ms(0), 0);
        assert_eq!(normalize_delta_limit(0), 100);
        assert_eq!(normalize_delta_limit(999), 200);
        assert!(prepare_sorted_read_cursors(&[]).unwrap().is_empty());
        assert!(SQL_FETCH_INLINE_MESSAGES_LATERAL.contains("JOIN LATERAL"));
        assert!(SQL_FETCH_TOMBSTONES_SINCE.contains("AND id > $2"));
        assert!(SQL_FETCH_EDITED_MESSAGES_SINCE.contains("edited_at IS NOT NULL"));
        assert!(SQL_UPDATE_MEMBER_READ_CURSOR.contains("last_read_epoch < $3"));
    }
}

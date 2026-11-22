//! Partition-pruned message edit/revoke and 90-180d revocation tombstones (`WP-06`, `US-011`,
//! `BLK-G2-03`, `HRK-G2-02`).
//!
//! Enforces Gate 2 invariants:
//! - Partition Pruning `[day - 1d, day + 2d)` combined with `PRIMARY KEY (conversation_id,
//!   timeline_epoch, seq_id, created_at)` so Edit/Revoke hits the exact daily partition in `< 0.1ms`
//!   without millisecond vs. microsecond rounding mismatches (`BLK-G2-03`).
//! - Edit restricted to author, `TEXT` messages only, `<= 16_384` UTF-8 bytes, within
//!   `RuntimeConfig::edit_window_secs` (default 24h; expired -> `403 FORBIDDEN`).
//! - Revoke clears `body_text` & `media_id`, writes a monotonic `message_tombstones` row
//!   (`id BIGINT IDENTITY`, 90–180d retention), marks `media_objects.status = 'REVOKED'` inside the
//!   DB transaction, and strictly POST-COMMIT deletes BOTH `object_key` and `thumbnail_object_key`
//!   via [`ObjectStorage::delete_objects`] (`MED-G2-01`, `HRK-G2-01`) before publishing
//!   [`BrokerEvent::MessageRevoked`].

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use sqlx::{FromRow, PgPool};
use tokio::sync::Mutex;
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::{Clock, SystemClock};
use chat_common::config::{MAX_TEXT_BYTES, RuntimeConfigStore};
use chat_common::error::AppError;
use chat_common::storage::ObjectStorage;
use chat_proto::v1 as proto;

use crate::broker::{BrokerEvent, BrokerTopic, MessageBroker};
use crate::seq_allocator::MessageKind;
use crate::watermark::StoredTombstoneRow;

/// Minimum allowed revocation tombstone retention window in days (`database-design.md` §1.1).
pub const MIN_TOMBSTONE_RETENTION_DAYS: i64 = 90;
/// Default revocation tombstone retention window in days (`database-design.md` §1.1).
pub const DEFAULT_TOMBSTONE_RETENTION_DAYS: i64 = 180;
/// Maximum allowed revocation tombstone retention window in days (`database-design.md` §1.1).
pub const MAX_TOMBSTONE_RETENTION_DAYS: i64 = 180;
/// Partition pruning lower bound offset from UTC day start (`day - 1d`, `BLK-G2-03`).
pub const PARTITION_PRUNE_BEFORE_DAYS: i64 = 1;
/// Partition pruning exclusive upper bound offset from UTC day start (`day + 2d`, `BLK-G2-03`).
pub const PARTITION_PRUNE_AFTER_DAYS: i64 = 2;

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

/// Partition pruning time window `[day - 1d, day + 2d)` in UTC (`BLK-G2-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartitionPruneWindow {
    pub start_inclusive: DateTime<Utc>,
    pub end_exclusive: DateTime<Utc>,
}

impl PartitionPruneWindow {
    /// Computes `[day - 1d, day + 2d)` anchored at the UTC midnight of `original_created_at_ms`.
    pub fn from_created_at_ms(original_created_at_ms: i64) -> Result<Self, AppError> {
        if original_created_at_ms <= 0 {
            return Err(AppError::InvalidInput {
                message: "original_created_at_ms must be a positive Unix timestamp".to_owned(),
            });
        }
        let ts = Utc
            .timestamp_millis_opt(original_created_at_ms)
            .single()
            .ok_or_else(|| AppError::InvalidInput {
                message: "invalid original_created_at_ms timestamp".to_owned(),
            })?;
        let day_start = ts
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|naive| Utc.from_utc_datetime(&naive))
            .ok_or_else(|| {
                AppError::Internal(Box::new(std::io::Error::other("utc day start overflow")))
            })?;
        Ok(Self {
            start_inclusive: day_start - Duration::days(PARTITION_PRUNE_BEFORE_DAYS),
            end_exclusive: day_start + Duration::days(PARTITION_PRUNE_AFTER_DAYS),
        })
    }

    /// Returns `true` when `ts` falls within `[start_inclusive, end_exclusive)`.
    #[must_use]
    pub fn contains(&self, ts: DateTime<Utc>) -> bool {
        ts >= self.start_inclusive && ts < self.end_exclusive
    }
}

/// Validated input for editing an existing text message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditMessageInput {
    pub conversation_id: Uuid,
    pub server_msg_id: Uuid,
    pub timeline_epoch: u32,
    pub seq_id: u64,
    pub original_created_at_ms: i64,
    pub new_body_text: String,
}

impl EditMessageInput {
    /// Parses and validates a Protobuf [`proto::EditMessageRequest`].
    pub fn from_proto(req: &proto::EditMessageRequest) -> Result<Self, AppError> {
        let conversation_id = parse_non_nil_uuid(&req.conversation_id, "conversation_id")?;
        let server_msg_id = parse_non_nil_uuid(&req.server_msg_id, "server_msg_id")?;
        let input = Self {
            conversation_id,
            server_msg_id,
            timeline_epoch: req.timeline_epoch,
            seq_id: req.seq_id,
            original_created_at_ms: req.original_created_at_ms,
            new_body_text: req.new_body_text.clone(),
        };
        input.validate()?;
        Ok(input)
    }

    /// Validates primary key coordinates, partition timestamp, and text body constraints.
    pub fn validate(&self) -> Result<PartitionPruneWindow, AppError> {
        if self.conversation_id.is_nil() || self.server_msg_id.is_nil() {
            return Err(AppError::InvalidInput {
                message: "conversation_id and server_msg_id must be non-nil UUIDs".to_owned(),
            });
        }
        if self.timeline_epoch == 0 || self.seq_id == 0 {
            return Err(AppError::InvalidInput {
                message: "timeline_epoch and seq_id must be >= 1".to_owned(),
            });
        }
        if self.new_body_text.is_empty() {
            return Err(AppError::InvalidInput {
                message: "new_body_text must not be empty".to_owned(),
            });
        }
        if self.new_body_text.len() > MAX_TEXT_BYTES as usize {
            return Err(AppError::PayloadTooLarge {
                message: format!("new_body_text exceeds maximum {MAX_TEXT_BYTES} UTF-8 bytes"),
            });
        }
        PartitionPruneWindow::from_created_at_ms(self.original_created_at_ms)
    }
}

/// Validated input for revoking an existing message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevokeMessageInput {
    pub conversation_id: Uuid,
    pub server_msg_id: Uuid,
    pub timeline_epoch: u32,
    pub seq_id: u64,
    pub original_created_at_ms: i64,
}

impl RevokeMessageInput {
    /// Parses and validates a Protobuf [`proto::RevokeMessageRequest`].
    pub fn from_proto(req: &proto::RevokeMessageRequest) -> Result<Self, AppError> {
        let conversation_id = parse_non_nil_uuid(&req.conversation_id, "conversation_id")?;
        let server_msg_id = parse_non_nil_uuid(&req.server_msg_id, "server_msg_id")?;
        let input = Self {
            conversation_id,
            server_msg_id,
            timeline_epoch: req.timeline_epoch,
            seq_id: req.seq_id,
            original_created_at_ms: req.original_created_at_ms,
        };
        input.validate()?;
        Ok(input)
    }

    /// Validates primary key coordinates and partition pruning timestamp.
    pub fn validate(&self) -> Result<PartitionPruneWindow, AppError> {
        if self.conversation_id.is_nil() || self.server_msg_id.is_nil() {
            return Err(AppError::InvalidInput {
                message: "conversation_id and server_msg_id must be non-nil UUIDs".to_owned(),
            });
        }
        if self.timeline_epoch == 0 || self.seq_id == 0 {
            return Err(AppError::InvalidInput {
                message: "timeline_epoch and seq_id must be >= 1".to_owned(),
            });
        }
        PartitionPruneWindow::from_created_at_ms(self.original_created_at_ms)
    }
}

/// Outcome of a committed message edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditMessageOutcome {
    pub conversation_id: Uuid,
    pub server_msg_id: Uuid,
    pub new_body_text: String,
    pub edited_at: DateTime<Utc>,
}

impl EditMessageOutcome {
    /// Converts into a Protobuf [`proto::EditMessageAck`].
    #[must_use]
    pub fn to_proto_ack(&self) -> proto::EditMessageAck {
        proto::EditMessageAck {
            conversation_id: self.conversation_id.to_string(),
            server_msg_id: self.server_msg_id.to_string(),
            edited_at_ms: self.edited_at.timestamp_millis(),
        }
    }

    /// Converts into a Protobuf [`proto::MessageEditedEvent`] for broker fanout.
    #[must_use]
    pub fn to_proto_event(&self) -> proto::MessageEditedEvent {
        proto::MessageEditedEvent {
            conversation_id: self.conversation_id.to_string(),
            server_msg_id: self.server_msg_id.to_string(),
            new_body_text: self.new_body_text.clone(),
            edited_at_ms: self.edited_at.timestamp_millis(),
        }
    }
}

/// Persisted DB output of a message revocation before post-COMMIT media deletion & broker fanout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevokeDbCommit {
    pub tombstone: StoredTombstoneRow,
    pub media_keys_to_delete: Vec<String>,
}

/// Outcome of a completed message revocation (including tombstone and deleted object keys).
#[derive(Debug, Clone, PartialEq)]
pub struct RevokeMessageOutcome {
    pub tombstone: proto::RevocationTombstone,
    pub deleted_media_keys: Vec<String>,
}

impl RevokeMessageOutcome {
    /// Converts into a Protobuf [`proto::RevokeMessageAck`].
    #[must_use]
    pub fn to_proto_ack(&self) -> proto::RevokeMessageAck {
        proto::RevokeMessageAck {
            conversation_id: self.tombstone.conversation_id.clone(),
            server_msg_id: self.tombstone.server_msg_id.clone(),
            revoked_at_ms: self.tombstone.revoked_at_ms,
        }
    }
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

/// Persistence boundary for [`TombstoneService`].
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
        let epoch_i32 =
            i32::try_from(input.timeline_epoch).map_err(|_| AppError::InvalidInput {
                message: "timeline_epoch overflow".to_owned(),
            })?;
        let seq_i64 = i64::try_from(input.seq_id).map_err(|_| AppError::InvalidInput {
            message: "seq_id overflow".to_owned(),
        })?;

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let member_role: Option<(String,)> = sqlx::query_as(SQL_SELECT_MEMBER_ROLE)
            .bind(input.conversation_id)
            .bind(actor_user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        if member_role.is_none() {
            return Err(AppError::Forbidden);
        }

        let msg = sqlx::query_as::<_, PrunedMessageRow>(SQL_SELECT_MESSAGE_PK_PRUNED)
            .bind(input.conversation_id)
            .bind(epoch_i32)
            .bind(seq_i64)
            .bind(input.server_msg_id)
            .bind(window.start_inclusive)
            .bind(window.end_exclusive)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?
            .ok_or(AppError::NotFound)?;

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
        let epoch_i32 =
            i32::try_from(input.timeline_epoch).map_err(|_| AppError::InvalidInput {
                message: "timeline_epoch overflow".to_owned(),
            })?;
        let seq_i64 = i64::try_from(input.seq_id).map_err(|_| AppError::InvalidInput {
            message: "seq_id overflow".to_owned(),
        })?;

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let member_role: Option<(String,)> = sqlx::query_as(SQL_SELECT_MEMBER_ROLE)
            .bind(input.conversation_id)
            .bind(actor_user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        let Some((role,)) = member_role else {
            return Err(AppError::Forbidden);
        };

        let msg = sqlx::query_as::<_, PrunedMessageRow>(SQL_SELECT_MESSAGE_PK_PRUNED)
            .bind(input.conversation_id)
            .bind(epoch_i32)
            .bind(seq_i64)
            .bind(input.server_msg_id)
            .bind(window.start_inclusive)
            .bind(window.end_exclusive)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?
            .ok_or(AppError::NotFound)?;

        validate_revoke_permission(actor_user_id, msg.sender_id, &role)?;

        let mut media_keys = Vec::new();
        if let Some(media_id) = msg.media_id {
            sqlx::query(SQL_MARK_MEDIA_OBJECT_REVOKED)
                .bind(media_id)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
            if let Some(key) = msg.media_object_key {
                media_keys.push(key);
            }
            if let Some(thumb_key) = msg.media_thumbnail_object_key {
                media_keys.push(thumb_key);
            }
        }

        if msg.revoked_at.is_none() {
            sqlx::query(SQL_UPDATE_REVOKE_MESSAGE_PK_PRUNED)
                .bind(input.conversation_id)
                .bind(epoch_i32)
                .bind(seq_i64)
                .bind(input.server_msg_id)
                .bind(window.start_inclusive)
                .bind(window.end_exclusive)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
        }

        let tombstone = sqlx::query_as::<_, StoredTombstoneRow>(SQL_UPSERT_TOMBSTONE)
            .bind(msg.conversation_id)
            .bind(msg.server_msg_id)
            .bind(msg.timeline_epoch)
            .bind(msg.seq_id)
            .bind(actor_user_id)
            .bind(now)
            .bind(tombstone_expires_at)
            .fetch_one(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(RevokeDbCommit {
            tombstone,
            media_keys_to_delete: media_keys,
        })
    }
}

/// Record stored inside [`InMemoryTombstoneStore`] for deterministic unit & integration tests.
#[derive(Debug, Clone)]
pub struct InMemoryMessageRecord {
    pub conversation_id: Uuid,
    pub timeline_epoch: u32,
    pub seq_id: u64,
    pub created_at: DateTime<Utc>,
    pub server_msg_id: Uuid,
    pub sender_id: Uuid,
    pub msg_type: MessageKind,
    pub body_text: Option<String>,
    pub media_id: Option<Uuid>,
    pub media_object_key: Option<String>,
    pub media_thumbnail_object_key: Option<String>,
    pub edited_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Default)]
struct InMemoryTombstoneState {
    members: HashMap<(Uuid, Uuid), String>,
    messages: HashMap<(Uuid, u32, u64), InMemoryMessageRecord>,
    revoked_media_ids: HashSet<Uuid>,
    tombstones: HashMap<(Uuid, Uuid), StoredTombstoneRow>,
    next_tombstone_id: i64,
    last_prune_window: Option<PartitionPruneWindow>,
}

/// Deterministic in-memory implementation of [`TombstoneStore`] for unit tests.
#[derive(Debug, Default)]
pub struct InMemoryTombstoneStore {
    state: Mutex<InMemoryTombstoneState>,
}

impl InMemoryTombstoneStore {
    /// Creates an empty in-memory tombstone store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a conversation member with their RBAC role (`OWNER`, `ADMIN`, `MEMBER`).
    pub async fn insert_member(&self, conversation_id: Uuid, user_id: Uuid, role: &str) {
        let mut guard = self.state.lock().await;
        guard
            .members
            .insert((conversation_id, user_id), role.to_owned());
    }

    /// Inserts a message row keyed by `(conversation_id, timeline_epoch, seq_id)`.
    pub async fn insert_message(&self, record: InMemoryMessageRecord) {
        let mut guard = self.state.lock().await;
        let key = (record.conversation_id, record.timeline_epoch, record.seq_id);
        guard.messages.insert(key, record);
    }

    /// Reads back a message row for test assertions.
    pub async fn get_message(
        &self,
        conversation_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Option<InMemoryMessageRecord> {
        let guard = self.state.lock().await;
        guard
            .messages
            .get(&(conversation_id, timeline_epoch, seq_id))
            .cloned()
    }

    /// Returns whether `media_id` has been marked `REVOKED`.
    pub async fn is_media_revoked(&self, media_id: Uuid) -> bool {
        let guard = self.state.lock().await;
        guard.revoked_media_ids.contains(&media_id)
    }

    /// Returns the last partition pruning window exercised by `edit_message_tx` / `revoke_message_tx`.
    pub async fn last_prune_window(&self) -> Option<PartitionPruneWindow> {
        let guard = self.state.lock().await;
        guard.last_prune_window
    }

    /// Returns all persisted tombstones ordered by monotonic `id ASC`.
    pub async fn list_tombstones(&self) -> Vec<StoredTombstoneRow> {
        let guard = self.state.lock().await;
        let mut rows: Vec<StoredTombstoneRow> = guard.tombstones.values().cloned().collect();
        rows.sort_by_key(|row| row.id);
        rows
    }
}

#[async_trait]
impl TombstoneStore for InMemoryTombstoneStore {
    async fn edit_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &EditMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        edit_window_secs: u64,
    ) -> Result<EditMessageOutcome, AppError> {
        let mut guard = self.state.lock().await;
        guard.last_prune_window = Some(window);

        if !guard
            .members
            .contains_key(&(input.conversation_id, actor_user_id))
        {
            return Err(AppError::Forbidden);
        }

        let key = (input.conversation_id, input.timeline_epoch, input.seq_id);
        let msg = guard.messages.get_mut(&key).ok_or(AppError::NotFound)?;
        if msg.server_msg_id != input.server_msg_id || !window.contains(msg.created_at) {
            return Err(AppError::NotFound);
        }

        validate_edit_eligibility(
            actor_user_id,
            msg.sender_id,
            msg.msg_type.as_db_str(),
            msg.created_at,
            msg.revoked_at,
            now,
            edit_window_secs,
        )?;

        msg.body_text = Some(input.new_body_text.clone());
        msg.edited_at = Some(now);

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
        _tombstone_expires_at: DateTime<Utc>,
    ) -> Result<RevokeDbCommit, AppError> {
        let mut guard = self.state.lock().await;
        guard.last_prune_window = Some(window);

        let role = guard
            .members
            .get(&(input.conversation_id, actor_user_id))
            .cloned()
            .ok_or(AppError::Forbidden)?;

        let key = (input.conversation_id, input.timeline_epoch, input.seq_id);
        let (msg_sender_id, media_id, media_keys, already_revoked) = {
            let msg = guard.messages.get(&key).ok_or(AppError::NotFound)?;
            if msg.server_msg_id != input.server_msg_id || !window.contains(msg.created_at) {
                return Err(AppError::NotFound);
            }
            let mut keys = Vec::new();
            if msg.media_id.is_some() {
                if let Some(ref primary) = msg.media_object_key {
                    keys.push(primary.clone());
                }
                if let Some(ref thumb) = msg.media_thumbnail_object_key {
                    keys.push(thumb.clone());
                }
            }
            (msg.sender_id, msg.media_id, keys, msg.revoked_at.is_some())
        };

        validate_revoke_permission(actor_user_id, msg_sender_id, &role)?;

        if let Some(mid) = media_id {
            guard.revoked_media_ids.insert(mid);
        }
        if !already_revoked && let Some(msg) = guard.messages.get_mut(&key) {
            msg.body_text = None;
            msg.media_id = None;
            msg.media_object_key = None;
            msg.media_thumbnail_object_key = None;
            msg.revoked_at = Some(now);
        }

        let tomb_key = (input.conversation_id, input.server_msg_id);
        let tombstone = if let Some(existing) = guard.tombstones.get(&tomb_key).cloned() {
            existing
        } else {
            guard.next_tombstone_id = guard.next_tombstone_id.saturating_add(1);
            let row = StoredTombstoneRow {
                id: guard.next_tombstone_id,
                conversation_id: input.conversation_id,
                server_msg_id: input.server_msg_id,
                timeline_epoch: i32::try_from(input.timeline_epoch).unwrap_or(1),
                seq_id: i64::try_from(input.seq_id).unwrap_or(1),
                revoked_by: Some(actor_user_id),
                revoked_at: now,
            };
            guard.tombstones.insert(tomb_key, row.clone());
            row
        };

        Ok(RevokeDbCommit {
            tombstone,
            media_keys_to_delete: media_keys,
        })
    }
}

/// Orchestrates partition-pruned Edit/Revoke, post-COMMIT media deletion, and broker fanout.
#[derive(Debug)]
pub struct TombstoneService<S: TombstoneStore> {
    store: S,
    storage: Arc<dyn ObjectStorage>,
    broker: Arc<dyn MessageBroker>,
    config_store: Arc<RuntimeConfigStore>,
    clock: Arc<dyn Clock>,
    tombstone_retention_days: i64,
}

impl TombstoneService<PgTombstoneStore> {
    /// Convenience constructor wired to `PgPool` and [`SystemClock`].
    #[must_use]
    pub fn from_pool(
        pool: PgPool,
        storage: Arc<dyn ObjectStorage>,
        broker: Arc<dyn MessageBroker>,
        config_store: Arc<RuntimeConfigStore>,
    ) -> Self {
        Self::new(
            PgTombstoneStore::new(pool),
            storage,
            broker,
            config_store,
            Arc::new(SystemClock),
            DEFAULT_TOMBSTONE_RETENTION_DAYS,
        )
    }
}

impl<S: TombstoneStore> TombstoneService<S> {
    /// Creates a [`TombstoneService`] with explicit dependencies and retention window (clamped to `90..=180` days).
    #[must_use]
    pub fn new(
        store: S,
        storage: Arc<dyn ObjectStorage>,
        broker: Arc<dyn MessageBroker>,
        config_store: Arc<RuntimeConfigStore>,
        clock: Arc<dyn Clock>,
        tombstone_retention_days: i64,
    ) -> Self {
        Self {
            store,
            storage,
            broker,
            config_store,
            clock,
            tombstone_retention_days: tombstone_retention_days
                .clamp(MIN_TOMBSTONE_RETENTION_DAYS, MAX_TOMBSTONE_RETENTION_DAYS),
        }
    }

    /// Edits a text message within `RuntimeConfig::edit_window_secs` and publishes
    /// [`BrokerEvent::MessageEdited`] strictly post-COMMIT.
    pub async fn edit_message(
        &self,
        actor_user_id: Uuid,
        input: &EditMessageInput,
    ) -> Result<EditMessageOutcome, AppError> {
        let window = input.validate()?;
        let now = self.clock.now_utc();
        let edit_window_secs = self.config_store.load().edit_window_secs;

        let outcome = self
            .store
            .edit_message_tx(actor_user_id, input, window, now, edit_window_secs)
            .await?;

        let event = outcome.to_proto_event();
        if let Err(err) = self
            .broker
            .publish(
                BrokerTopic::Conversation(outcome.conversation_id),
                BrokerEvent::MessageEdited(event),
            )
            .await
        {
            warn!(
                service = "sync-engine",
                conversation_id = %outcome.conversation_id,
                error_code = err.error_code().as_str(),
                "failed to publish MessageEdited event to broker"
            );
        }

        info!(
            service = "sync-engine",
            conversation_id = %outcome.conversation_id,
            server_msg_id = %outcome.server_msg_id,
            "committed partition-pruned message edit"
        );
        Ok(outcome)
    }

    /// Revokes a message, persists a 90–180d `message_tombstones` row, deletes BOTH `object_key`
    /// and `thumbnail_object_key` strictly post-COMMIT, and publishes [`BrokerEvent::MessageRevoked`].
    pub async fn revoke_message(
        &self,
        actor_user_id: Uuid,
        input: &RevokeMessageInput,
    ) -> Result<RevokeMessageOutcome, AppError> {
        let window = input.validate()?;
        let now = self.clock.now_utc();
        let expires_at = now + Duration::days(self.tombstone_retention_days);

        let committed = self
            .store
            .revoke_message_tx(actor_user_id, input, window, now, expires_at)
            .await?;

        let mut deleted_media_keys = Vec::new();
        if !committed.media_keys_to_delete.is_empty() {
            match self
                .storage
                .delete_objects(&committed.media_keys_to_delete)
                .await
            {
                Ok(()) => {
                    deleted_media_keys.clone_from(&committed.media_keys_to_delete);
                }
                Err(err) => {
                    warn!(
                        service = "sync-engine",
                        conversation_id = %input.conversation_id,
                        server_msg_id = %input.server_msg_id,
                        key_count = committed.media_keys_to_delete.len(),
                        error_code = err.error_code().as_str(),
                        "post-commit object storage deletion failed for revoked media"
                    );
                }
            }
        }

        let proto_tombstone = stored_tombstone_to_proto(&committed.tombstone)?;
        let event = proto::MessageRevokedEvent {
            tombstone: Some(proto_tombstone.clone()),
        };

        if let Err(err) = self
            .broker
            .publish(
                BrokerTopic::Conversation(input.conversation_id),
                BrokerEvent::MessageRevoked(event),
            )
            .await
        {
            warn!(
                service = "sync-engine",
                conversation_id = %input.conversation_id,
                error_code = err.error_code().as_str(),
                "failed to publish MessageRevoked event to broker"
            );
        }

        info!(
            service = "sync-engine",
            conversation_id = %input.conversation_id,
            server_msg_id = %input.server_msg_id,
            tombstone_id = proto_tombstone.tombstone_id,
            deleted_objects = deleted_media_keys.len(),
            "committed partition-pruned message revocation"
        );

        Ok(RevokeMessageOutcome {
            tombstone: proto_tombstone,
            deleted_media_keys,
        })
    }
}

fn validate_edit_eligibility(
    actor_user_id: Uuid,
    sender_id: Uuid,
    msg_type: &str,
    created_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    edit_window_secs: u64,
) -> Result<(), AppError> {
    if actor_user_id != sender_id {
        return Err(AppError::Forbidden);
    }
    if revoked_at.is_some() {
        return Err(AppError::Conflict {
            message: "revoked message cannot be edited".to_owned(),
        });
    }
    if msg_type != MessageKind::Text.as_db_str() {
        return Err(AppError::InvalidInput {
            message: "only TEXT messages can be edited".to_owned(),
        });
    }
    let elapsed_secs = now.signed_duration_since(created_at).num_seconds();
    let window_i64 = i64::try_from(edit_window_secs).unwrap_or(i64::MAX);
    if elapsed_secs > window_i64 {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

fn validate_revoke_permission(
    actor_user_id: Uuid,
    sender_id: Uuid,
    member_role: &str,
) -> Result<(), AppError> {
    if actor_user_id == sender_id || matches!(member_role, "OWNER" | "ADMIN") {
        return Ok(());
    }
    Err(AppError::Forbidden)
}

fn parse_non_nil_uuid(raw: &str, field: &str) -> Result<Uuid, AppError> {
    let parsed = Uuid::parse_str(raw).map_err(|_| AppError::InvalidInput {
        message: format!("invalid {field} UUID"),
    })?;
    if parsed.is_nil() {
        return Err(AppError::InvalidInput {
            message: format!("{field} must be a non-nil UUID"),
        });
    }
    Ok(parsed)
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::{Duration, TimeZone, Utc};
    use tempfile::tempdir;
    use uuid::Uuid;

    use chat_common::clock::FixedClock;
    use chat_common::config::{MAX_TEXT_BYTES, RuntimeConfig, RuntimeConfigStore};
    use chat_common::error::ErrorCode;
    use chat_common::storage::{LocalFsStorage, ObjectStorage as _};

    use super::{
        DEFAULT_TOMBSTONE_RETENTION_DAYS, EditMessageInput, InMemoryMessageRecord,
        InMemoryTombstoneStore, PartitionPruneWindow, RevokeMessageInput, TombstoneService,
    };
    use crate::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};
    use crate::seq_allocator::MessageKind;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn utc_dt(
        year: i32,
        month: u32,
        day: u32,
        h: u32,
        m: u32,
        s: u32,
    ) -> Result<chrono::DateTime<Utc>, String> {
        Utc.with_ymd_and_hms(year, month, day, h, m, s)
            .single()
            .ok_or_else(|| "invalid UTC date".to_owned())
    }

    #[test]
    fn partition_prune_window_computes_exact_minus_1d_to_plus_2d_utc_day_bounds() -> TestResult {
        // Arrange: timestamp near midnight 2026-11-22 23:59:59.500Z
        let ts = utc_dt(2026, 11, 22, 23, 59, 59)? + Duration::milliseconds(500);

        // Act
        let window = PartitionPruneWindow::from_created_at_ms(ts.timestamp_millis())?;

        // Assert
        assert_eq!(window.start_inclusive, utc_dt(2026, 11, 21, 0, 0, 0)?);
        assert_eq!(window.end_exclusive, utc_dt(2026, 11, 24, 0, 0, 0)?);
        assert!(window.contains(ts));
        assert!(!window.contains(utc_dt(2026, 11, 24, 0, 0, 0)?));
        Ok(())
    }

    #[tokio::test]
    async fn edit_message_within_24h_updates_text_and_publishes_broker_event() -> TestResult {
        // Arrange
        let created_at = utc_dt(2026, 11, 22, 10, 0, 0)?;
        let clock = Arc::new(FixedClock::new(created_at + Duration::hours(2)));
        let dir = tempdir()?;
        let storage = Arc::new(LocalFsStorage::new(dir.path(), "https://chat.local"));
        let broker = Arc::new(InProcessBroker::default());
        let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default())?);
        let store = InMemoryTombstoneStore::new();

        let conv_id = Uuid::now_v7();
        let author_id = Uuid::now_v7();
        let msg_id = Uuid::now_v7();
        store.insert_member(conv_id, author_id, "MEMBER").await;
        store
            .insert_message(InMemoryMessageRecord {
                conversation_id: conv_id,
                timeline_epoch: 1,
                seq_id: 42,
                created_at,
                server_msg_id: msg_id,
                sender_id: author_id,
                msg_type: MessageKind::Text,
                body_text: Some("original".to_owned()),
                media_id: None,
                media_object_key: None,
                media_thumbnail_object_key: None,
                edited_at: None,
                revoked_at: None,
            })
            .await;

        let mut sub = broker.subscribe(BrokerTopic::Conversation(conv_id)).await?;
        let service = TombstoneService::new(
            store,
            storage,
            Arc::clone(&broker) as Arc<dyn crate::broker::MessageBroker>,
            config_store,
            clock,
            DEFAULT_TOMBSTONE_RETENTION_DAYS,
        );

        let input = EditMessageInput {
            conversation_id: conv_id,
            server_msg_id: msg_id,
            timeline_epoch: 1,
            seq_id: 42,
            original_created_at_ms: created_at.timestamp_millis(),
            new_body_text: "edited body".to_owned(),
        };

        // Act
        let outcome = service.edit_message(author_id, &input).await?;
        let delivered = sub
            .recv()
            .await
            .map_err(|e| format!("broker recv error: {e:?}"))?;

        // Assert
        assert_eq!(outcome.new_body_text, "edited body");
        assert_eq!(outcome.edited_at, created_at + Duration::hours(2));
        assert!(matches!(
            delivered.event,
            BrokerEvent::MessageEdited(ev) if ev.new_body_text == "edited body" && ev.server_msg_id == msg_id.to_string()
        ));
        Ok(())
    }

    fn sample_record(
        conv_id: Uuid,
        seq_id: u64,
        created_at: chrono::DateTime<Utc>,
        server_msg_id: Uuid,
        sender_id: Uuid,
        msg_type: MessageKind,
    ) -> InMemoryMessageRecord {
        InMemoryMessageRecord {
            conversation_id: conv_id,
            timeline_epoch: 1,
            seq_id,
            created_at,
            server_msg_id,
            sender_id,
            msg_type,
            body_text: (msg_type == MessageKind::Text).then(|| "old text".to_owned()),
            media_id: (msg_type == MessageKind::Media).then(Uuid::now_v7),
            media_object_key: None,
            media_thumbnail_object_key: None,
            edited_at: None,
            revoked_at: None,
        }
    }

    #[tokio::test]
    async fn edit_message_past_edit_window_or_non_text_or_oversized_is_rejected() -> TestResult {
        // Arrange
        let created_at = utc_dt(2026, 11, 20, 10, 0, 0)?;
        let recent_at = created_at + Duration::seconds(86_300);
        let clock = Arc::new(FixedClock::new(created_at + Duration::seconds(86_401)));
        let dir = tempdir()?;
        let storage = Arc::new(LocalFsStorage::new(dir.path(), "https://chat.local"));
        let broker = Arc::new(InProcessBroker::default());
        let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default())?);
        let store = InMemoryTombstoneStore::new();

        let conv_id = Uuid::now_v7();
        let author_id = Uuid::now_v7();
        let text_msg_id = Uuid::now_v7();
        let media_msg_id = Uuid::now_v7();
        store.insert_member(conv_id, author_id, "MEMBER").await;
        store
            .insert_message(sample_record(
                conv_id,
                1,
                created_at,
                text_msg_id,
                author_id,
                MessageKind::Text,
            ))
            .await;
        store
            .insert_message(sample_record(
                conv_id,
                2,
                recent_at,
                media_msg_id,
                author_id,
                MessageKind::Media,
            ))
            .await;

        let service = TombstoneService::new(
            store,
            storage,
            broker,
            config_store,
            clock,
            DEFAULT_TOMBSTONE_RETENTION_DAYS,
        );

        // Act
        let expired_err = service
            .edit_message(
                author_id,
                &EditMessageInput {
                    conversation_id: conv_id,
                    server_msg_id: text_msg_id,
                    timeline_epoch: 1,
                    seq_id: 1,
                    original_created_at_ms: created_at.timestamp_millis(),
                    new_body_text: "too late".to_owned(),
                },
            )
            .await;
        let non_text_err = service
            .edit_message(
                author_id,
                &EditMessageInput {
                    conversation_id: conv_id,
                    server_msg_id: media_msg_id,
                    timeline_epoch: 1,
                    seq_id: 2,
                    original_created_at_ms: recent_at.timestamp_millis(),
                    new_body_text: "cannot edit media".to_owned(),
                },
            )
            .await;
        let oversized_err = service
            .edit_message(
                author_id,
                &EditMessageInput {
                    conversation_id: conv_id,
                    server_msg_id: text_msg_id,
                    timeline_epoch: 1,
                    seq_id: 1,
                    original_created_at_ms: created_at.timestamp_millis(),
                    new_body_text: "a".repeat(MAX_TEXT_BYTES as usize + 1),
                },
            )
            .await;

        // Assert
        assert_eq!(
            expired_err.err().map(|e| e.error_code()),
            Some(ErrorCode::Forbidden)
        );
        assert_eq!(
            non_text_err.err().map(|e| e.error_code()),
            Some(ErrorCode::InvalidInput)
        );
        assert_eq!(
            oversized_err.err().map(|e| e.error_code()),
            Some(ErrorCode::PayloadTooLarge)
        );
        Ok(())
    }

    #[tokio::test]
    async fn revoke_media_message_prunes_partition_deletes_main_and_thumb_and_writes_tombstone()
    -> TestResult {
        // Arrange
        let created_at = utc_dt(2026, 11, 22, 8, 30, 0)?;
        let revoked_at = utc_dt(2026, 11, 22, 9, 0, 0)?;
        let clock = Arc::new(FixedClock::new(revoked_at));
        let dir = tempdir()?;
        let local_fs = Arc::new(LocalFsStorage::new(dir.path(), "https://chat.local"));
        let main_key = "msg/2026-11-22/media-1".to_owned();
        let thumb_key = "msg/2026-11-22/media-1_thumb".to_owned();
        local_fs.write_bytes(&main_key, b"main-image-bytes").await?;
        local_fs
            .write_bytes(&thumb_key, b"thumb-image-bytes")
            .await?;

        let broker = Arc::new(InProcessBroker::default());
        let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default())?);
        let store = InMemoryTombstoneStore::new();

        let conv_id = Uuid::now_v7();
        let author_id = Uuid::now_v7();
        let admin_id = Uuid::now_v7();
        let outsider_id = Uuid::now_v7();
        let msg_id = Uuid::now_v7();
        let media_id = Uuid::now_v7();

        store.insert_member(conv_id, author_id, "MEMBER").await;
        store.insert_member(conv_id, admin_id, "ADMIN").await;
        store
            .insert_message(InMemoryMessageRecord {
                conversation_id: conv_id,
                timeline_epoch: 2,
                seq_id: 99,
                created_at,
                server_msg_id: msg_id,
                sender_id: author_id,
                msg_type: MessageKind::Media,
                body_text: Some("caption".to_owned()),
                media_id: Some(media_id),
                media_object_key: Some(main_key.clone()),
                media_thumbnail_object_key: Some(thumb_key.clone()),
                edited_at: None,
                revoked_at: None,
            })
            .await;

        let mut sub = broker.subscribe(BrokerTopic::Conversation(conv_id)).await?;
        let service = TombstoneService::new(
            store,
            Arc::clone(&local_fs) as Arc<dyn chat_common::storage::ObjectStorage>,
            Arc::clone(&broker) as Arc<dyn crate::broker::MessageBroker>,
            config_store,
            clock,
            DEFAULT_TOMBSTONE_RETENTION_DAYS,
        );

        let wrong_day_req = RevokeMessageInput {
            conversation_id: conv_id,
            server_msg_id: msg_id,
            timeline_epoch: 2,
            seq_id: 99,
            original_created_at_ms: (created_at + Duration::days(5)).timestamp_millis(),
        };
        let valid_req = RevokeMessageInput {
            conversation_id: conv_id,
            server_msg_id: msg_id,
            timeline_epoch: 2,
            seq_id: 99,
            original_created_at_ms: created_at.timestamp_millis(),
        };

        // Act
        let outsider_res = service.revoke_message(outsider_id, &valid_req).await;
        let wrong_partition_res = service.revoke_message(admin_id, &wrong_day_req).await;
        let revoked = service.revoke_message(admin_id, &valid_req).await?;
        let delivered = sub
            .recv()
            .await
            .map_err(|e| format!("broker recv error: {e:?}"))?;

        // Assert
        assert_eq!(
            outsider_res.err().map(|e| e.error_code()),
            Some(ErrorCode::Forbidden)
        );
        assert_eq!(
            wrong_partition_res.err().map(|e| e.error_code()),
            Some(ErrorCode::NotFound)
        );
        assert_eq!(revoked.tombstone.tombstone_id, 1);
        assert_eq!(revoked.tombstone.seq_id, 99);
        assert_eq!(revoked.tombstone.timeline_epoch, 2);
        assert_eq!(
            revoked.deleted_media_keys,
            vec![main_key.clone(), thumb_key.clone()]
        );
        assert!(local_fs.head_object(&main_key).await?.is_none());
        assert!(local_fs.head_object(&thumb_key).await?.is_none());
        assert!(matches!(
            delivered.event,
            BrokerEvent::MessageRevoked(ev)
                if ev.tombstone.as_ref().is_some_and(|t| t.tombstone_id == 1 && t.server_msg_id == msg_id.to_string())
        ));
        Ok(())
    }
}

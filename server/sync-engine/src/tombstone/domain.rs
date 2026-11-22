//! Pure domain logic for partition-pruned Edit/Revoke and tombstones (0% SQL, 0% Clock).

use chrono::{DateTime, Duration, TimeZone, Utc};
use uuid::Uuid;

use chat_common::config::MAX_TEXT_BYTES;
use chat_common::error::AppError;
use chat_proto::v1 as proto;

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
        validate_pk_identifiers(
            self.conversation_id,
            self.server_msg_id,
            self.timeline_epoch,
            self.seq_id,
        )?;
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
        validate_pk_identifiers(
            self.conversation_id,
            self.server_msg_id,
            self.timeline_epoch,
            self.seq_id,
        )?;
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

#[must_use]
pub(super) fn clamp_retention_days(days: i64) -> i64 {
    days.clamp(MIN_TOMBSTONE_RETENTION_DAYS, MAX_TOMBSTONE_RETENTION_DAYS)
}

pub(super) fn convert_pk_coords(timeline_epoch: u32, seq_id: u64) -> Result<(i32, i64), AppError> {
    let epoch_i32 = i32::try_from(timeline_epoch).map_err(|_| AppError::InvalidInput {
        message: "timeline_epoch overflow".to_owned(),
    })?;
    let seq_i64 = i64::try_from(seq_id).map_err(|_| AppError::InvalidInput {
        message: "seq_id overflow".to_owned(),
    })?;
    Ok((epoch_i32, seq_i64))
}

pub(super) fn validate_edit_eligibility(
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

pub(super) fn validate_revoke_permission(
    actor_user_id: Uuid,
    sender_id: Uuid,
    member_role: &str,
) -> Result<(), AppError> {
    if actor_user_id == sender_id || matches!(member_role, "OWNER" | "ADMIN") {
        return Ok(());
    }
    Err(AppError::Forbidden)
}

pub(super) fn stored_tombstone_to_proto(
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

fn validate_pk_identifiers(
    conversation_id: Uuid,
    server_msg_id: Uuid,
    timeline_epoch: u32,
    seq_id: u64,
) -> Result<(), AppError> {
    if conversation_id.is_nil() || server_msg_id.is_nil() {
        return Err(AppError::InvalidInput {
            message: "conversation_id and server_msg_id must be non-nil UUIDs".to_owned(),
        });
    }
    if timeline_epoch == 0 || seq_id == 0 {
        return Err(AppError::InvalidInput {
            message: "timeline_epoch and seq_id must be >= 1".to_owned(),
        });
    }
    Ok(())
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

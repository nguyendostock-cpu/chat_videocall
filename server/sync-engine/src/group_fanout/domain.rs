//! Pure group fanout domain logic & validation (0% SQL, 0% Clock).

use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

/// Maximum online group recipients fanned out directly per message on a 2 GB VPS (`US-010`).
pub const MAX_ONLINE_GROUP_FANOUT_MEMBERS: usize = 50;

/// Summary emitted after fanning out a committed message across `MessageBroker`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupFanoutReport {
    pub conversation_id: Uuid,
    pub sender_id: Uuid,
    pub timeline_epoch: u32,
    pub seq_id: u64,
    /// Number of subscribers notified on `BrokerTopic::Conversation(conversation_id)`.
    pub conversation_topic_subscribers: usize,
    /// Number of sender devices notified via `BrokerTopic::User(sender_id)` (self multi-device echo).
    pub self_echo_subscribers: usize,
    /// Number of distinct non-sender online members that received direct user-topic delivery (`<= 50`).
    pub online_recipients_notified: usize,
    /// Total recipient device connections notified across `BrokerTopic::User(member_id)`.
    pub recipient_device_deliveries: usize,
    /// Non-sender members with 0 active user-topic subscribers (eligible for offline Push fallback).
    pub offline_recipient_ids: Vec<Uuid>,
    /// Non-sender members deferred to conversation-topic / watermark catch-up when online cap (`50`) is reached.
    pub deferred_recipient_ids: Vec<Uuid>,
    /// Always `true` when sender's read cursor was advanced to `(timeline_epoch, seq_id)` so `unread_count == 0`.
    pub sender_read_cursor_advanced: bool,
}

/// Parsed, validated target metadata extracted from a committed [`proto::MessageItem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ValidatedFanoutTarget {
    pub(super) conversation_id: Uuid,
    pub(super) sender_id: Uuid,
    pub(super) timeline_epoch: u32,
    pub(super) seq_id: u64,
}

/// Clamps the online recipient fanout cap strictly to `1..=MAX_ONLINE_GROUP_FANOUT_MEMBERS`.
#[must_use]
pub(super) fn clamp_online_recipients(requested: usize) -> usize {
    requested.clamp(1, MAX_ONLINE_GROUP_FANOUT_MEMBERS)
}

/// Parses and validates conversation/sender UUIDs and allocated sequence coordinates.
pub(super) fn parse_fanout_target(
    message: &proto::MessageItem,
) -> Result<ValidatedFanoutTarget, AppError> {
    let conversation_id = parse_uuid(&message.conversation_id, "conversation_id")?;
    let sender_id = parse_uuid(&message.sender_id, "sender_id")?;
    if message.timeline_epoch == 0 || message.seq_id == 0 {
        return Err(AppError::InvalidInput {
            message: "message must have allocated timeline_epoch >= 1 and seq_id >= 1".to_owned(),
        });
    }
    Ok(ValidatedFanoutTarget {
        conversation_id,
        sender_id,
        timeline_epoch: message.timeline_epoch,
        seq_id: message.seq_id,
    })
}

/// Returns `true` when `(timeline_epoch, seq_id)` strictly advances a member's read cursor.
#[must_use]
pub(super) const fn should_advance_read_cursor(
    last_read_epoch: u32,
    last_read_seq_id: u64,
    timeline_epoch: u32,
    seq_id: u64,
) -> bool {
    last_read_epoch < timeline_epoch
        || (last_read_epoch == timeline_epoch && last_read_seq_id < seq_id)
}

fn parse_uuid(raw: &str, field: &str) -> Result<Uuid, AppError> {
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

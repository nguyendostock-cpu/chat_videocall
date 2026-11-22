//! Pure domain types and validation for `seq_id` allocation (0% SQL, 0% Clock).

use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

use chat_common::config::MAX_TEXT_BYTES;
use chat_common::error::AppError;
use chat_proto::v1 as proto;

/// Retention duration for cross-midnight `message_idempotency` records (72 hours).
pub const IDEMPOTENCY_TTL_HOURS: i64 = 72;

/// Allowed database `messages.msg_type` values matching `chk_messages_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Text,
    Media,
    CallEvent,
    SystemGroup,
}

impl MessageKind {
    /// Canonical database string (`chk_messages_type`).
    #[must_use]
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Text => "TEXT",
            Self::Media => "MEDIA",
            Self::CallEvent => "CALL_EVENT",
            Self::SystemGroup => "SYSTEM_GROUP",
        }
    }

    /// Parses from the database `msg_type` column.
    pub fn from_db_str(value: &str) -> Result<Self, AppError> {
        match value {
            "TEXT" => Ok(Self::Text),
            "MEDIA" => Ok(Self::Media),
            "CALL_EVENT" => Ok(Self::CallEvent),
            "SYSTEM_GROUP" => Ok(Self::SystemGroup),
            _ => Err(AppError::InvalidInput {
                message: format!("unsupported msg_type: {value}"),
            }),
        }
    }

    /// Converts from a Protobuf `chat.v1.MessageType`.
    pub fn from_proto(value: proto::MessageType) -> Result<Self, AppError> {
        match value {
            proto::MessageType::Text => Ok(Self::Text),
            proto::MessageType::Media => Ok(Self::Media),
            proto::MessageType::CallEvent => Ok(Self::CallEvent),
            proto::MessageType::SystemGroup => Ok(Self::SystemGroup),
            proto::MessageType::Unspecified => Err(AppError::InvalidInput {
                message: "message type must be specified".to_owned(),
            }),
        }
    }

    /// Converts into a Protobuf `chat.v1.MessageType`.
    #[must_use]
    pub const fn to_proto(self) -> proto::MessageType {
        match self {
            Self::Text => proto::MessageType::Text,
            Self::Media => proto::MessageType::Media,
            Self::CallEvent => proto::MessageType::CallEvent,
            Self::SystemGroup => proto::MessageType::SystemGroup,
        }
    }
}

/// Validated message write input passed into [`super::SeqAllocator::allocate_message`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocateMessageInput {
    pub conversation_id: Uuid,
    pub sender_id: Uuid,
    pub client_msg_id: Uuid,
    pub msg_type: MessageKind,
    pub body_text: Option<String>,
    pub media_id: Option<Uuid>,
    pub reply_to_msg_id: Option<Uuid>,
    /// Compact JSON object string stored in `messages.metadata_json` (defaults to `"{}"`).
    pub metadata_json: String,
}

impl AllocateMessageInput {
    /// Validates payload constraints before touching the database.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.conversation_id.is_nil() || self.sender_id.is_nil() || self.client_msg_id.is_nil() {
            return Err(AppError::InvalidInput {
                message: "conversation_id, sender_id and client_msg_id must be non-nil UUIDs"
                    .to_owned(),
            });
        }
        if let Some(body) = self.body_text.as_deref()
            && body.len() > MAX_TEXT_BYTES as usize
        {
            return Err(AppError::PayloadTooLarge {
                message: format!("body_text exceeds maximum {MAX_TEXT_BYTES} UTF-8 bytes"),
            });
        }
        self.validate_kind_fields()?;
        if !self.metadata_json.is_empty()
            && serde_json::from_str::<serde_json::Value>(&self.metadata_json).is_err()
        {
            return Err(AppError::InvalidInput {
                message: "metadata_json must be valid JSON".to_owned(),
            });
        }
        Ok(())
    }

    /// Parses and validates a Protobuf [`proto::SendMessageRequest`] for an authenticated sender.
    pub fn from_proto(sender_id: Uuid, req: &proto::SendMessageRequest) -> Result<Self, AppError> {
        let conversation_id = parse_required_uuid(&req.conversation_id, "conversation_id")?;
        let client_msg_id = parse_required_uuid(&req.client_msg_id, "client_msg_id")?;
        let proto_type =
            proto::MessageType::try_from(req.msg_type).unwrap_or(proto::MessageType::Unspecified);
        let msg_type = MessageKind::from_proto(proto_type)?;
        let body_text = (!req.body_text.is_empty()).then(|| req.body_text.clone());
        let media_id = parse_optional_uuid(&req.media_id, "media_id")?;
        let reply_to_msg_id = parse_optional_uuid(&req.reply_to_msg_id, "reply_to_msg_id")?;

        let input = Self {
            conversation_id,
            sender_id,
            client_msg_id,
            msg_type,
            body_text,
            media_id,
            reply_to_msg_id,
            metadata_json: "{}".to_owned(),
        };
        input.validate()?;
        Ok(input)
    }

    /// Returns a normalized JSON string for persistence (`"{}"` when empty).
    #[must_use]
    pub(super) fn normalized_metadata_json(&self) -> &str {
        if self.metadata_json.is_empty() {
            "{}"
        } else {
            self.metadata_json.as_str()
        }
    }

    fn validate_kind_fields(&self) -> Result<(), AppError> {
        match self.msg_type {
            MessageKind::Text if self.body_text.as_deref().is_none_or(str::is_empty) => {
                Err(AppError::InvalidInput {
                    message: "TEXT message requires non-empty body_text".to_owned(),
                })
            }
            MessageKind::Media if self.media_id.as_ref().is_none_or(Uuid::is_nil) => {
                Err(AppError::InvalidInput {
                    message: "MEDIA message requires valid media_id".to_owned(),
                })
            }
            MessageKind::Text
            | MessageKind::Media
            | MessageKind::CallEvent
            | MessageKind::SystemGroup => Ok(()),
        }
    }
}

/// Result of atomic sequence allocation and persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocatedMessage {
    pub conversation_id: Uuid,
    pub client_msg_id: Uuid,
    pub server_msg_id: Uuid,
    pub timeline_epoch: u32,
    pub seq_id: u64,
    pub created_at: DateTime<Utc>,
    pub is_duplicate: bool,
}

impl AllocatedMessage {
    /// Converts into a wire [`proto::SendMessageAck`] frame.
    #[must_use]
    pub fn to_proto_ack(&self) -> proto::SendMessageAck {
        proto::SendMessageAck {
            conversation_id: self.conversation_id.to_string(),
            client_msg_id: self.client_msg_id.to_string(),
            server_msg_id: self.server_msg_id.to_string(),
            timeline_epoch: self.timeline_epoch,
            seq_id: self.seq_id,
            created_at_ms: self.created_at.timestamp_millis(),
            is_duplicate: self.is_duplicate,
        }
    }
}

/// Pure calculation of the 72-hour idempotency expiration timestamp from an injected `now`.
#[must_use]
pub(super) fn compute_idempotency_expiry(now: DateTime<Utc>) -> DateTime<Utc> {
    now + Duration::hours(IDEMPOTENCY_TTL_HOURS)
}

/// Pure arithmetic computing the next monotonic sequence coordinates from locked DB values.
pub(super) fn compute_next_allocation_coords(
    head_seq_id: i64,
    timeline_epoch: i32,
) -> Result<(i64, u32, u64), AppError> {
    let next_seq_i64 = head_seq_id.checked_add(1).ok_or_else(|| {
        AppError::Internal(Box::new(std::io::Error::other("head_seq_id overflow")))
    })?;
    let epoch_u32 = u32::try_from(timeline_epoch).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
    })?;
    let seq_u64 = u64::try_from(next_seq_i64)
        .map_err(|_| AppError::Internal(Box::new(std::io::Error::other("negative seq_id"))))?;
    Ok((next_seq_i64, epoch_u32, seq_u64))
}

fn parse_required_uuid(raw: &str, field: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(raw).map_err(|_| AppError::InvalidInput {
        message: format!("invalid {field} UUID"),
    })
}

fn parse_optional_uuid(raw: &str, field: &str) -> Result<Option<Uuid>, AppError> {
    if raw.is_empty() {
        return Ok(None);
    }
    parse_required_uuid(raw, field).map(Some)
}

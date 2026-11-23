//! Validated Zero-PII domain types for 1-1 P2P call signaling (`WP-15`, `US-017`).

use std::fmt;

use serde_json::json;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::Redacted;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::seq_allocator::{AllocateMessageInput, MessageKind};

use crate::push::CallPushMediaKind;

/// Default ringing timeout before emitting `CallTimeout` and a missed call event (`45s`).
pub const DEFAULT_RING_TIMEOUT_MS: i64 = 45_000;
/// Simultaneous `CallInvite` glare resolution window (`< 500 ms`, `US-017` AC#2).
pub const GLARE_WINDOW_MS: i64 = 500;
/// Hard ceiling on concurrently tracked in-memory 1-1 calls to protect VPS 2 GB RAM.
pub const MAX_ACTIVE_CALLS: usize = 4_096;
/// Maximum `call_id` length accepted from wire frames.
pub const MAX_CALL_ID_CHARS: usize = 128;
/// Maximum cancel/reject/hangup reason string length.
pub const MAX_REASON_CHARS: usize = 64;

/// Lifecycle phase of an in-memory 1-1 P2P call session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPhase {
    /// `CallInvite` sent; awaiting `CallAnswer`, `CallReject`, `CallCancel`, or `45s` timeout.
    Ringing,
    /// Callee accepted on `callee_winning_device_id`; media/ICE exchange active.
    Active,
}

/// Terminal call classification persisted into `MESSAGE_TYPE_CALL_EVENT` metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallEndOutcome {
    Missed,
    Canceled,
    Rejected,
    Completed,
}

impl CallEndOutcome {
    /// Canonical lowercase metadata value (`missed` | `canceled` | `rejected` | `completed`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missed => "missed",
            Self::Canceled => "canceled",
            Self::Rejected => "rejected",
            Self::Completed => "completed",
        }
    }
}

/// Active or ringing 1-1 call session tracked in memory (holds zero raw SDP or ICE data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallSession {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub caller_user_id: Uuid,
    pub caller_device_id: Uuid,
    pub callee_user_id: Uuid,
    pub callee_winning_device_id: Option<Uuid>,
    pub media_kind: CallPushMediaKind,
    pub phase: CallPhase,
    pub created_at_ms: i64,
    pub answered_at_ms: Option<i64>,
}

/// Verified `DIRECT` conversation context returned by [`super::DirectRoomChecker`].
#[derive(Clone, PartialEq, Eq)]
pub struct DirectRoomInfo {
    pub conversation_id: Uuid,
    pub peer_user_id: Uuid,
    pub caller_display_name: String,
}

impl fmt::Debug for DirectRoomInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectRoomInfo")
            .field("conversation_id", &self.conversation_id)
            .field("peer_user_id", &self.peer_user_id)
            .field("caller_display_name", &"[REDACTED]")
            .finish()
    }
}

/// Terminal 1-1 call history record persisted as `MESSAGE_TYPE_CALL_EVENT` with `seq_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallEventRecord {
    pub conversation_id: Uuid,
    pub actor_user_id: Uuid,
    pub call_id: String,
    pub media_kind: CallPushMediaKind,
    pub outcome: CallEndOutcome,
    pub duration_secs: u64,
    pub started_at_ms: i64,
    pub ended_at_ms: i64,
}

impl CallEventRecord {
    /// Serializes structured Zero-PII metadata JSON stored in `messages.metadata_json`.
    #[must_use]
    pub fn to_metadata_json(&self) -> String {
        json!({
            "call_id": self.call_id,
            "media_kind": self.media_kind.as_str(),
            "outcome": self.outcome.as_str(),
            "duration_secs": self.duration_secs,
            "started_at_ms": self.started_at_ms,
            "ended_at_ms": self.ended_at_ms,
        })
        .to_string()
    }

    /// Converts this call event into a `chat-sync-engine` `AllocateMessageInput` (`CALL_EVENT`).
    #[must_use]
    pub fn to_allocate_message_input(&self) -> AllocateMessageInput {
        AllocateMessageInput {
            conversation_id: self.conversation_id,
            sender_id: self.actor_user_id,
            client_msg_id: Uuid::now_v7(),
            msg_type: MessageKind::CallEvent,
            body_text: Some(self.to_metadata_json()),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: self.to_metadata_json(),
        }
    }
}

/// Persisted `MESSAGE_TYPE_CALL_EVENT` coordinates returned by [`super::CallEventRecorder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedCallEvent {
    pub conversation_id: Uuid,
    pub server_msg_id: Uuid,
    pub client_msg_id: Uuid,
    pub timeline_epoch: u32,
    pub seq_id: u64,
    pub created_at_ms: i64,
}

impl RecordedCallEvent {
    /// Builds a `MessageDeliver` wire frame carrying the sequenced `MESSAGE_TYPE_CALL_EVENT`.
    #[must_use]
    pub fn to_message_deliver(&self, record: &CallEventRecord) -> proto::WirePayload {
        proto::WirePayload {
            body: Some(wire_payload::Body::MessageDeliver(proto::MessageDeliver {
                message: Some(proto::MessageItem {
                    server_msg_id: self.server_msg_id.to_string(),
                    client_msg_id: self.client_msg_id.to_string(),
                    conversation_id: self.conversation_id.to_string(),
                    timeline_epoch: self.timeline_epoch,
                    seq_id: self.seq_id,
                    sender_id: record.actor_user_id.to_string(),
                    msg_type: proto::MessageType::CallEvent as i32,
                    body_text: record.to_metadata_json(),
                    media: None,
                    reply_to_msg_id: String::new(),
                    created_at_ms: self.created_at_ms,
                    edited_at_ms: 0,
                    revoked_at_ms: 0,
                    e2ee_ciphertext: Vec::new(),
                    system_event: None,
                }),
            })),
        }
    }
}

/// Validated `CallInvite` boundary type wrapping raw `sdp_offer` in [`Redacted`].
#[derive(Debug, Clone)]
pub struct ValidatedCallInvite {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub media_kind: CallPushMediaKind,
    pub sdp_offer: Redacted<String>,
    pub created_at_ms: i64,
}

impl ValidatedCallInvite {
    /// Parses and validates a raw wire [`proto::CallInvite`].
    pub fn parse(invite: proto::CallInvite, server_now_ms: i64) -> Result<Self, AppError> {
        let call_id = parse_call_id(&invite.call_id)?;
        let conversation_id =
            Uuid::parse_str(&invite.conversation_id).map_err(|_| AppError::InvalidInput {
                message: "invalid conversation_id UUID".to_owned(),
            })?;
        if conversation_id.is_nil() {
            return Err(AppError::InvalidInput {
                message: "conversation_id must not be nil".to_owned(),
            });
        }
        let proto_kind = proto::CallMediaKind::try_from(invite.media_kind)
            .unwrap_or(proto::CallMediaKind::Unspecified);
        let media_kind = CallPushMediaKind::from_proto(proto_kind)?;
        if invite.sdp_offer.trim().is_empty() {
            return Err(AppError::InvalidInput {
                message: "sdp_offer must not be empty".to_owned(),
            });
        }
        Ok(Self {
            call_id,
            conversation_id,
            media_kind,
            sdp_offer: Redacted::new(invite.sdp_offer),
            created_at_ms: server_now_ms,
        })
    }

    /// Reconstructs the wire [`proto::CallInvite`] stamped with verified caller metadata.
    #[must_use]
    pub fn to_wire_invite(
        &self,
        caller_user_id: Uuid,
        caller_device_id: Uuid,
    ) -> proto::CallInvite {
        let proto_kind = match self.media_kind {
            CallPushMediaKind::Audio => proto::CallMediaKind::Audio,
            CallPushMediaKind::Video => proto::CallMediaKind::Video,
        };
        proto::CallInvite {
            call_id: self.call_id.clone(),
            conversation_id: self.conversation_id.to_string(),
            caller_user_id: caller_user_id.to_string(),
            caller_device_id: caller_device_id.to_string(),
            media_kind: proto_kind as i32,
            sdp_offer: self.sdp_offer.expose().clone(),
            created_at_ms: self.created_at_ms,
        }
    }
}

/// Validated `CallAnswer` boundary type wrapping raw `sdp_answer` in [`Redacted`].
#[derive(Debug, Clone)]
pub struct ValidatedCallAnswer {
    pub call_id: String,
    pub sdp_answer: Redacted<String>,
}

impl ValidatedCallAnswer {
    /// Parses and validates a raw wire [`proto::CallAnswer`].
    pub fn parse(answer: proto::CallAnswer) -> Result<Self, AppError> {
        let call_id = parse_call_id(&answer.call_id)?;
        if answer.sdp_answer.trim().is_empty() {
            return Err(AppError::InvalidInput {
                message: "sdp_answer must not be empty".to_owned(),
            });
        }
        Ok(Self {
            call_id,
            sdp_answer: Redacted::new(answer.sdp_answer),
        })
    }
}

/// Validated `CallIceCandidate` boundary type wrapping candidate IP string in [`Redacted`].
#[derive(Debug, Clone)]
pub struct ValidatedIceCandidate {
    pub call_id: String,
    pub candidate: Redacted<String>,
    pub sdp_mid: String,
    pub sdp_mline_index: u32,
}

impl ValidatedIceCandidate {
    /// Parses and validates a raw wire [`proto::CallIceCandidate`].
    pub fn parse(msg: proto::CallIceCandidate) -> Result<Self, AppError> {
        let call_id = parse_call_id(&msg.call_id)?;
        if msg.candidate.trim().is_empty() {
            return Err(AppError::InvalidInput {
                message: "ICE candidate must not be empty".to_owned(),
            });
        }
        Ok(Self {
            call_id,
            candidate: Redacted::new(msg.candidate),
            sdp_mid: msg.sdp_mid,
            sdp_mline_index: msg.sdp_mline_index,
        })
    }
}

/// Validated `CallIceRestart` boundary type wrapping raw SDP in [`Redacted`].
#[derive(Debug, Clone)]
pub struct ValidatedIceRestart {
    pub call_id: String,
    pub sdp_offer: Redacted<String>,
    pub is_answer: bool,
}

impl ValidatedIceRestart {
    /// Parses and validates a raw wire [`proto::CallIceRestart`].
    pub fn parse(msg: proto::CallIceRestart) -> Result<Self, AppError> {
        let call_id = parse_call_id(&msg.call_id)?;
        if msg.sdp_offer.trim().is_empty() {
            return Err(AppError::InvalidInput {
                message: "ICE restart SDP must not be empty".to_owned(),
            });
        }
        Ok(Self {
            call_id,
            sdp_offer: Redacted::new(msg.sdp_offer),
            is_answer: msg.is_answer,
        })
    }
}

/// Zero-PII `Debug` wrapper for any signaling [`wire_payload::Body`] (redacts SDP & ICE IPs).
pub struct RedactedSignalSummary<'a>(pub &'a wire_payload::Body);

impl fmt::Debug for RedactedSignalSummary<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            wire_payload::Body::CallInvite(m) => f
                .debug_struct("CallInvite")
                .field("call_id", &m.call_id)
                .field("conversation_id", &m.conversation_id)
                .field("sdp_offer", &"[REDACTED]")
                .finish(),
            wire_payload::Body::CallRinging(m) => f
                .debug_struct("CallRinging")
                .field("call_id", &m.call_id)
                .finish(),
            wire_payload::Body::CallAnswer(m) => f
                .debug_struct("CallAnswer")
                .field("call_id", &m.call_id)
                .field("sdp_answer", &"[REDACTED]")
                .finish(),
            wire_payload::Body::CallReject(m) => f
                .debug_struct("CallReject")
                .field("call_id", &m.call_id)
                .finish(),
            wire_payload::Body::CallCancel(m) => f
                .debug_struct("CallCancel")
                .field("call_id", &m.call_id)
                .finish(),
            wire_payload::Body::CallHangup(m) => f
                .debug_struct("CallHangup")
                .field("call_id", &m.call_id)
                .finish(),
            wire_payload::Body::CallIceCandidate(m) => f
                .debug_struct("CallIceCandidate")
                .field("call_id", &m.call_id)
                .field("candidate", &"[REDACTED]")
                .finish(),
            wire_payload::Body::CallIceRestart(m) => f
                .debug_struct("CallIceRestart")
                .field("call_id", &m.call_id)
                .field("is_answer", &m.is_answer)
                .field("sdp_offer", &"[REDACTED]")
                .finish(),
            wire_payload::Body::CallMediaStateUpdate(m) => f
                .debug_struct("CallMediaStateUpdate")
                .field("call_id", &m.call_id)
                .field("mic_muted", &m.mic_muted)
                .field("camera_enabled", &m.camera_enabled)
                .finish(),
            _ => f.write_str("UnsupportedCallSignal"),
        }
    }
}

/// Validates a non-empty bounded `call_id` string.
pub(crate) fn parse_call_id(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_CALL_ID_CHARS {
        return Err(AppError::InvalidInput {
            message: format!("call_id must be 1..={MAX_CALL_ID_CHARS} characters"),
        });
    }
    Ok(trimmed.to_owned())
}

/// Sanitizes an optional wire termination reason string to a safe bounded token.
#[must_use]
pub fn sanitize_reason(raw: &str, default_reason: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_REASON_CHARS)
        .collect();
    if cleaned.is_empty() {
        default_reason.to_owned()
    } else {
        cleaned
    }
}

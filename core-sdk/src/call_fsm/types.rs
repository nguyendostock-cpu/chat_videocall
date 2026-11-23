//! Core 1-1 P2P Call FSM domain states, media kinds, termination reasons, session metadata,
//! and errors (`US-017`, `US-018`, `US-020`, `US-021`).

use chat_proto::v1 as proto;
use thiserror::Error;

pub use super::commands::{CallCommand, CallEffect};

/// Deterministic lifecycle states for a 1-1 P2P and SFU-upgraded call (`US-017`, `US-020`, `US-026`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallState {
    Idle,
    OutgoingRinging,
    IncomingRinging,
    Connecting,
    Active,
    Reconnecting,
    UpgradingToSfu,
    ActiveSfu,
    Ended,
}

/// Media kind negotiated for a 1-1 P2P call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallMediaKind {
    Audio,
    Video,
}

impl CallMediaKind {
    /// Converts to the Protobuf `CallMediaKind` wire enum.
    #[must_use]
    pub const fn to_proto(self) -> proto::CallMediaKind {
        match self {
            Self::Audio => proto::CallMediaKind::Audio,
            Self::Video => proto::CallMediaKind::Video,
        }
    }

    /// Converts from a Protobuf `CallMediaKind` `i32` wire value (defaults to `Audio`).
    #[must_use]
    pub fn from_proto_i32(raw: i32) -> Self {
        match proto::CallMediaKind::try_from(raw) {
            Ok(proto::CallMediaKind::Video) => Self::Video,
            _ => Self::Audio,
        }
    }
}

/// Canonical termination reason for a 1-1 call (`signaling.proto`, `US-017`, `US-020`, `US-021`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallEndReason {
    Normal,
    Declined,
    Dnd,
    Canceled,
    Busy,
    Timeout,
    AnsweredElsewhere,
    NetworkLost,
    MediaError,
    CallKitAcceptTimeout,
    PeerKicked,
}

impl CallEndReason {
    /// Canonical wire string for `CallReject`, `CallCancel`, and `CallHangup` frames.
    #[must_use]
    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Declined => "DECLINED",
            Self::Dnd => "DND",
            Self::Canceled => "CANCELED",
            Self::Busy => "BUSY",
            Self::Timeout => "TIMEOUT",
            Self::AnsweredElsewhere => "ANSWERED_ELSEWHERE",
            Self::NetworkLost | Self::CallKitAcceptTimeout => "NETWORK_LOST",
            Self::MediaError => "MEDIA_ERROR",
            Self::PeerKicked => "PEER_KICKED",
        }
    }

    /// Parses a wire reason string (case-insensitive) into a [`CallEndReason`].
    #[must_use]
    pub fn from_wire_str(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "DECLINED" => Self::Declined,
            "DND" => Self::Dnd,
            "CANCELED" | "CANCELLED" => Self::Canceled,
            "BUSY" => Self::Busy,
            "TIMEOUT" => Self::Timeout,
            "ANSWERED_ELSEWHERE" => Self::AnsweredElsewhere,
            "NETWORK_LOST" => Self::NetworkLost,
            "MEDIA_ERROR" => Self::MediaError,
            "PEER_KICKED" => Self::PeerKicked,
            _ => Self::Normal,
        }
    }
}

/// Non-PII metadata describing the active or most recent 1-1 call session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallSessionMeta {
    pub call_id: String,
    pub conversation_id: String,
    pub local_user_id: String,
    pub local_device_id: String,
    pub remote_user_id: String,
    pub media_kind: CallMediaKind,
    pub is_caller: bool,
    pub started_at_ms: i64,
    pub connected_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
    pub end_reason: Option<CallEndReason>,
}

/// Local track and Audio-First fallback flags synchronized via `CallMediaStateUpdate`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallMediaState {
    pub mic_muted: bool,
    pub camera_enabled: bool,
    pub user_camera_muted: bool,
    pub screen_share_active: bool,
    pub audio_first_fallback_active: bool,
}

impl CallMediaState {
    /// Default media state for a new call of `media_kind`.
    #[must_use]
    pub const fn for_kind(media_kind: CallMediaKind) -> Self {
        let video = matches!(media_kind, CallMediaKind::Video);
        Self {
            mic_muted: false,
            camera_enabled: video,
            user_camera_muted: !video,
            screen_share_active: false,
            audio_first_fallback_active: false,
        }
    }
}

/// Errors returned when an invalid command or transition is applied to [`super::fsm::CallFsm`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CallFsmError {
    #[error("invalid call input: {0}")]
    InvalidInput(&'static str),
    #[error("invalid call transition from {from:?} on {action}")]
    InvalidTransition {
        from: CallState,
        action: &'static str,
    },
    #[error("call_id mismatch for active call")]
    CallIdMismatch,
}

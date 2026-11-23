//! Types, commands, and Zero-PII effects for [`super::session::SfuSessionManager`].

use std::fmt;

use chat_proto::v1 as proto;

use crate::secrets::SecretString;
use crate::transport::CoreErrorCode;

/// Minimum participant count targeted for an SFU group session (`US-025`).
pub const MIN_SFU_PARTICIPANTS: usize = 3;
/// Maximum allowed `CallJoinToken` lifetime in seconds (`<= 300s`, `ADR-009`).
pub const MAX_CALL_JOIN_TOKEN_TTL_SECS: u64 = 300;
/// Maximum invitee acceptance wait before cancelling a P2P->SFU invite (`45_000 ms`, `US-026`).
pub const P2P_UPGRADE_INVITE_TIMEOUT_MS: u64 = 45_000;
/// Maximum jitter honored before sending SFU renegotiation (`<= 2_500 ms` inside `5_000 ms` SLA).
pub const RECONNECT_MEDIA_MAX_JITTER_MS: u64 = 2_500;

/// Media stream kind carried inside an SFU room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SfuMediaTrackKind {
    Audio,
    Video,
    ScreenShare,
}

/// Lifecycle phase of [`super::session::SfuSessionManager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SfuSessionPhase {
    Idle,
    Active1to1,
    AwaitingThirdPartyAccept,
    UpgradingFromP2p,
    Joining,
    Active,
    ReconnectingMedia,
    Ended,
}

/// Terminal reason when an SFU session closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SfuEndReason {
    Normal,
    PeerKicked,
    RoomCapacityReached,
    ReconnectTimeout,
    TokenExpired,
    Error,
}

/// Wire actions supported by `SfuControlRequest` (`proto/v1/signaling.proto`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SfuControlActionKind {
    Join,
    CreateTransport,
    ConnectTransport,
    Produce,
    Consume,
    PauseConsumer,
    ResumeConsumer,
    SetLayers,
    Leave,
}

impl SfuControlActionKind {
    /// Canonical wire string matching `signaling.proto`.
    #[must_use]
    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::Join => "JOIN",
            Self::CreateTransport => "CREATE_TRANSPORT",
            Self::ConnectTransport => "CONNECT_TRANSPORT",
            Self::Produce => "PRODUCE",
            Self::Consume => "CONSUME",
            Self::PauseConsumer => "PAUSE_CONSUMER",
            Self::ResumeConsumer => "RESUME_CONSUMER",
            Self::SetLayers => "SET_LAYERS",
            Self::Leave => "LEAVE",
        }
    }

    /// Parses a wire action string (case-insensitive).
    #[must_use]
    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "JOIN" => Some(Self::Join),
            "CREATE_TRANSPORT" => Some(Self::CreateTransport),
            "CONNECT_TRANSPORT" => Some(Self::ConnectTransport),
            "PRODUCE" => Some(Self::Produce),
            "CONSUME" => Some(Self::Consume),
            "PAUSE_CONSUMER" => Some(Self::PauseConsumer),
            "RESUME_CONSUMER" => Some(Self::ResumeConsumer),
            "SET_LAYERS" => Some(Self::SetLayers),
            "LEAVE" => Some(Self::Leave),
            _ => None,
        }
    }
}

/// Tracked participant inside an SFU room (`3..=16`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SfuParticipant {
    pub user_id: String,
    pub can_publish: bool,
    pub can_screen_share: bool,
}

/// Tracked remote media producer announced by `NEW_PRODUCER`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SfuRemoteProducer {
    pub producer_id: String,
    pub peer_user_id: String,
    pub kind: SfuMediaTrackKind,
}

/// Parameters for upgrading an active 1-1 P2P call via Make-Before-Break (`US-026`).
#[derive(Clone, PartialEq, Eq)]
pub struct MakeBeforeBreakUpgradeInput {
    pub call_id: String,
    pub room_id: String,
    pub signaling_endpoint: String,
    pub call_join_token: SecretString,
    pub expires_in_secs: u64,
    pub can_publish: bool,
    pub can_screen_share: bool,
    pub participant_user_ids: Vec<String>,
}

impl fmt::Debug for MakeBeforeBreakUpgradeInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MakeBeforeBreakUpgradeInput")
            .field("call_id", &self.call_id)
            .field("room_id", &self.room_id)
            .field("signaling_endpoint", &self.signaling_endpoint)
            .field("call_join_token", &"[REDACTED]")
            .field("expires_in_secs", &self.expires_in_secs)
            .field("can_publish", &self.can_publish)
            .field("can_screen_share", &self.can_screen_share)
            .field("participant_count", &self.participant_user_ids.len())
            .finish()
    }
}

/// Parameters for joining an SFU group call room directly (`US-025`).
#[derive(Clone, PartialEq, Eq)]
pub struct DirectSfuJoinInput {
    pub room_id: String,
    pub signaling_endpoint: String,
    pub call_join_token: SecretString,
    pub expires_in_secs: u64,
    pub can_publish: bool,
    pub can_screen_share: bool,
    pub participant_user_ids: Vec<String>,
}

impl fmt::Debug for DirectSfuJoinInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectSfuJoinInput")
            .field("room_id", &self.room_id)
            .field("signaling_endpoint", &self.signaling_endpoint)
            .field("call_join_token", &"[REDACTED]")
            .field("expires_in_secs", &self.expires_in_secs)
            .field("can_publish", &self.can_publish)
            .field("can_screen_share", &self.can_screen_share)
            .field("participant_count", &self.participant_user_ids.len())
            .finish()
    }
}

/// Side effect emitted by [`super::session::SfuSessionManager`] (Zero-PII `Debug`).
#[derive(Clone, PartialEq)]
pub enum SfuSessionEffect {
    SendWireSignal(Box<proto::WirePayload>),
    OpenSfuTransport {
        room_id: String,
        signaling_endpoint: String,
        for_make_before_break: bool,
    },
    CloseSfuTransport {
        room_id: String,
    },
    CloseLegacyP2pPeerConnection {
        call_id: String,
    },
    StateChanged {
        from: SfuSessionPhase,
        to: SfuSessionPhase,
        room_id: Option<String>,
    },
    UpgradeRolledBackToP2p {
        call_id: String,
        room_id: Option<String>,
        code: CoreErrorCode,
        reason: String,
    },
    MediaReconnected {
        room_id: String,
        elapsed_ms: u64,
    },
    TokenRefreshRequired {
        room_id: String,
    },
    ParticipantJoined {
        room_id: String,
        user_id: String,
    },
    ParticipantLeft {
        room_id: String,
        user_id: String,
        kicked: bool,
    },
    RemoteProducerUpdated {
        room_id: String,
        producer: SfuRemoteProducer,
        active: bool,
    },
    ActiveSpeakersChanged {
        room_id: String,
        speaker_user_ids: Vec<String>,
    },
    KickedFromRoom {
        room_id: String,
    },
    SessionEnded {
        room_id: String,
        reason: SfuEndReason,
        code: Option<CoreErrorCode>,
    },
}

impl fmt::Debug for SfuSessionEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SendWireSignal(p) => f
                .debug_struct("SendWireSignal")
                .field("kind", &wire_kind_label(p.body.as_ref()))
                .finish(),
            Self::OpenSfuTransport {
                room_id,
                signaling_endpoint,
                for_make_before_break,
            } => f
                .debug_struct("OpenSfuTransport")
                .field("room_id", room_id)
                .field("signaling_endpoint", signaling_endpoint)
                .field("for_make_before_break", for_make_before_break)
                .finish(),
            Self::CloseSfuTransport { room_id } => f
                .debug_struct("CloseSfuTransport")
                .field("room_id", room_id)
                .finish(),
            Self::CloseLegacyP2pPeerConnection { call_id } => f
                .debug_struct("CloseLegacyP2pPeerConnection")
                .field("call_id", call_id)
                .finish(),
            Self::StateChanged { from, to, room_id } => f
                .debug_struct("StateChanged")
                .field("from", from)
                .field("to", to)
                .field("room_id", room_id)
                .finish(),
            other => fmt_aux_effect(other, f),
        }
    }
}

fn fmt_aux_effect(eff: &SfuSessionEffect, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match eff {
        SfuSessionEffect::UpgradeRolledBackToP2p {
            call_id,
            room_id,
            code,
            reason,
        } => f
            .debug_struct("UpgradeRolledBackToP2p")
            .field("call_id", call_id)
            .field("room_id", room_id)
            .field("code", code)
            .field("reason", reason)
            .finish(),
        SfuSessionEffect::MediaReconnected {
            room_id,
            elapsed_ms,
        } => f
            .debug_struct("MediaReconnected")
            .field("room_id", room_id)
            .field("elapsed_ms", elapsed_ms)
            .finish(),
        SfuSessionEffect::TokenRefreshRequired { room_id } => f
            .debug_struct("TokenRefreshRequired")
            .field("room_id", room_id)
            .finish(),
        SfuSessionEffect::ParticipantJoined { room_id, user_id } => f
            .debug_struct("ParticipantJoined")
            .field("room_id", room_id)
            .field("user_id", user_id)
            .finish(),
        SfuSessionEffect::ParticipantLeft {
            room_id,
            user_id,
            kicked,
        } => f
            .debug_struct("ParticipantLeft")
            .field("room_id", room_id)
            .field("user_id", user_id)
            .field("kicked", kicked)
            .finish(),
        other => fmt_terminal_effect(other, f),
    }
}

fn fmt_terminal_effect(eff: &SfuSessionEffect, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match eff {
        SfuSessionEffect::RemoteProducerUpdated {
            room_id,
            producer,
            active,
        } => f
            .debug_struct("RemoteProducerUpdated")
            .field("room_id", room_id)
            .field("producer", producer)
            .field("active", active)
            .finish(),
        SfuSessionEffect::ActiveSpeakersChanged {
            room_id,
            speaker_user_ids,
        } => f
            .debug_struct("ActiveSpeakersChanged")
            .field("room_id", room_id)
            .field("speaker_user_ids", speaker_user_ids)
            .finish(),
        SfuSessionEffect::KickedFromRoom { room_id } => f
            .debug_struct("KickedFromRoom")
            .field("room_id", room_id)
            .finish(),
        SfuSessionEffect::SessionEnded {
            room_id,
            reason,
            code,
        } => f
            .debug_struct("SessionEnded")
            .field("room_id", room_id)
            .field("reason", reason)
            .field("code", code)
            .finish(),
        _ => f.write_str("SfuSessionEffect"),
    }
}

const fn wire_kind_label(body: Option<&proto::wire_payload::Body>) -> &'static str {
    use proto::wire_payload::Body;
    match body {
        Some(Body::CallInviteThirdParty(_)) => "CallInviteThirdParty",
        Some(Body::SfuControlRequest(_)) => "SfuControlRequest([TOKEN REDACTED])",
        Some(_) => "OtherWirePayload",
        None => "EmptyWirePayload",
    }
}

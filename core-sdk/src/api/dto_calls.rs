//! Phase 2/3 Call Signaling (1-1 P2P) and SFU Control Plane DTOs (`api-design.md` §4.2).

use std::fmt;

/// Media kind for a 1-1 P2P call (`AUDIO` vs. `VIDEO`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallMediaKindDto {
    Audio,
    Video,
}

/// STUN / TURN server descriptor returned by `GET /api/v1/calls/ice-servers`.
#[derive(Clone, PartialEq, Eq)]
pub struct IceServerDto {
    pub urls: Vec<String>,
    pub username: Option<String>,
    pub credential: Option<String>,
}

impl fmt::Debug for IceServerDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IceServerDto")
            .field("urls", &self.urls)
            .field("has_username", &self.username.is_some())
            .field(
                "credential",
                &self.credential.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// ICE server list and credential TTL configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IceServersConfigDto {
    pub ttl_secs: u64,
    pub ice_servers: Vec<IceServerDto>,
}

/// Trickle ICE candidate forwarded across FRB v2 (`Zero-PII` Debug hides raw IP candidate).
#[derive(Clone, PartialEq, Eq)]
pub struct IceCandidateDto {
    pub candidate: String,
    pub sdp_mid: String,
    pub sdp_mline_index: u32,
}

impl fmt::Debug for IceCandidateDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IceCandidateDto")
            .field("candidate", &"[REDACTED]")
            .field("sdp_mid", &self.sdp_mid)
            .field("sdp_mline_index", &self.sdp_mline_index)
            .finish()
    }
}

/// Active call media track toggles (mic, camera, screen share, audio-first fallback).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallMediaStateDto {
    pub mic_muted: bool,
    pub camera_enabled: bool,
    pub screen_share_active: bool,
    pub audio_first_fallback_active: bool,
}

/// SFU join metadata returned by group call start/join and Make-Before-Break upgrade (`GĐ3`).
#[derive(Clone, PartialEq, Eq)]
pub struct SfuJoinInfoDto {
    pub call_id: String,
    pub room_id: String,
    pub sfu_endpoint: String,
    pub call_join_token: String,
    pub expires_in_secs: u64,
    pub participant_user_ids: Vec<String>,
    pub can_publish: bool,
    pub can_screen_share: bool,
    pub sframe_required: bool,
}

impl fmt::Debug for SfuJoinInfoDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SfuJoinInfoDto")
            .field("call_id", &self.call_id)
            .field("room_id", &self.room_id)
            .field("sfu_endpoint", &self.sfu_endpoint)
            .field("call_join_token", &"[REDACTED]")
            .field("expires_in_secs", &self.expires_in_secs)
            .field("participant_count", &self.participant_user_ids.len())
            .field("can_publish", &self.can_publish)
            .field("can_screen_share", &self.can_screen_share)
            .field("sframe_required", &self.sframe_required)
            .finish()
    }
}

/// Incoming call signaling event emitted over `CoreEvent::CallSignalReceived`.
#[derive(Clone, PartialEq, Eq)]
pub struct CallSignalEventDto {
    pub call_id: String,
    pub event_type: String,
    pub payload_json: String,
}

impl fmt::Debug for CallSignalEventDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallSignalEventDto")
            .field("call_id", &self.call_id)
            .field("event_type", &self.event_type)
            .field("payload_json", &"[REDACTED]")
            .finish()
    }
}

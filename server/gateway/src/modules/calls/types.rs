//! DTOs for `/api/v1/calls/{regions,ice-servers,{call_id}/sfu-token}` (`US-018`, `US-025`, `US-037`, `US-044`).

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Default Ed25519 JWT issuer stamped on SFU `CallJoinToken` tokens.
pub const DEFAULT_SFU_TOKEN_ISSUER: &str = "chat-gateway";
/// Default Ed25519 JWT audience stamped on SFU `CallJoinToken` tokens.
pub const DEFAULT_SFU_TOKEN_AUDIENCE: &str = "chat-sfu";
/// Maximum allowed `call_id` length on `/api/v1/calls/{call_id}/sfu-token`.
pub const MAX_CALL_ID_CHARS: usize = 128;
/// Maximum allowed `room_id` length in SFU join token requests.
pub const MAX_ROOM_ID_CHARS: usize = 128;

/// Optional `?region=` query parameter for `/api/v1/calls/ice-servers` and `/sfu-token`.
#[derive(Debug, Default, Deserialize)]
pub struct RegionQuery {
    pub region: Option<String>,
}

/// STUN / TURN server descriptor returned to WebRTC clients (`api-design.md` §3.2 F).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct IceServerEntry {
    pub urls: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

impl fmt::Debug for IceServerEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IceServerEntry")
            .field("urls", &self.urls)
            .field("has_username", &self.username.is_some())
            .field(
                "credential",
                &self.credential.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Response payload for `GET /api/v1/calls/ice-servers[?region=]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IceServersResponse {
    pub ttl_secs: u64,
    pub ice_servers: Vec<IceServerEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_region: Option<String>,
    pub failover_applied: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fallback_regions: Vec<String>,
    pub turn_client_ip_bound: bool,
}

/// Fallback SFU signaling endpoint advertised for multi-region failover (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackSfuEndpoint {
    pub region: String,
    pub sfu_endpoint: String,
}

/// Media region directory entry returned by `GET /api/v1/calls/regions` (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRegionEndpointDto {
    pub region_code: String,
    pub display_name: String,
    pub sfu_signaling_endpoint: String,
    pub health_status: String,
    pub cpu_core_pct: u8,
    pub priority_weight: i16,
}

/// `GET /api/v1/calls/regions` response listing available Geo-SFU / TURN regions (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRegionsResponse {
    pub regions: Vec<MediaRegionEndpointDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_region: Option<String>,
}

/// Request payload for `POST /api/v1/calls/{call_id}/sfu-token` (`api-design.md` §3.2 F).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct IssueSfuTokenRequest {
    pub conversation_id: Option<Uuid>,
    pub room_id: Option<String>,
    pub can_publish: Option<bool>,
    pub can_screen_share: Option<bool>,
    pub ttl_secs: Option<u64>,
    pub preferred_region: Option<String>,
}

/// Response payload for `POST /api/v1/calls/{call_id}/sfu-token` (`200 OK`, Zero-PII `Debug`).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct IssueSfuTokenResponse {
    pub room_id: String,
    pub sfu_endpoint: String,
    pub call_join_token: String,
    pub expires_in_secs: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_publish: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_screen_share: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    pub failover_applied: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fallback_sfu_endpoints: Vec<FallbackSfuEndpoint>,
    pub sframe_required: bool,
}

impl fmt::Debug for IssueSfuTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssueSfuTokenResponse")
            .field("room_id", &self.room_id)
            .field("sfu_endpoint", &self.sfu_endpoint)
            .field("call_join_token", &"[REDACTED]")
            .field("expires_in_secs", &self.expires_in_secs)
            .field("can_publish", &self.can_publish)
            .field("can_screen_share", &self.can_screen_share)
            .field("region", &self.region)
            .field("failover_applied", &self.failover_applied)
            .field("fallback_sfu_endpoints", &self.fallback_sfu_endpoints)
            .field("sframe_required", &self.sframe_required)
            .finish()
    }
}

/// Parsed and validated SFU token issuance request (`Parse, Don't Validate`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedSfuTokenInput {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub room_id: String,
    pub explicit_room_id: bool,
    pub can_publish: bool,
    pub can_screen_share: bool,
    pub ttl_secs: u64,
}

/// Verified conversation membership metadata returned by [`super::CallMembershipChecker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallMembershipInfo {
    pub conversation_id: Uuid,
    pub conv_type: String,
    pub sframe_required: bool,
}

/// Active 1-1 P2P call recovery metadata returned by `GET /api/v1/calls/active` (Zero-PII).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveP2pCallDto {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub peer_user_id: Uuid,
    pub peer_display_name: String,
    pub media_kind: String,
    pub role: String,
    pub phase: String,
    pub started_at_ms: i64,
    pub answered_at_ms: i64,
    pub grace_remaining_secs: u32,
}

impl fmt::Debug for ActiveP2pCallDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActiveP2pCallDto")
            .field("call_id", &self.call_id)
            .field("conversation_id", &self.conversation_id)
            .field("peer_user_id", &self.peer_user_id)
            .field("peer_display_name", &"[REDACTED]")
            .field("media_kind", &self.media_kind)
            .field("role", &self.role)
            .field("phase", &self.phase)
            .field("started_at_ms", &self.started_at_ms)
            .field("answered_at_ms", &self.answered_at_ms)
            .field("grace_remaining_secs", &self.grace_remaining_secs)
            .finish()
    }
}

/// Active SFU group room eligible for voluntary rejoin on `GET /api/v1/calls/active`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveSfuRoomDto {
    pub room_id: String,
    pub conversation_id: Uuid,
    pub room_title: String,
    pub participant_count: u32,
    pub sframe_required: bool,
}

impl fmt::Debug for ActiveSfuRoomDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActiveSfuRoomDto")
            .field("room_id", &self.room_id)
            .field("conversation_id", &self.conversation_id)
            .field("room_title", &"[REDACTED]")
            .field("participant_count", &self.participant_count)
            .field("sframe_required", &self.sframe_required)
            .finish()
    }
}

/// Response payload for `GET /api/v1/calls/active` (`api-design.md` §3.2 F, Wave 5 Track C).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveCallsResponse {
    pub server_time_ms: i64,
    pub active_p2p_call: Option<ActiveP2pCallDto>,
    pub active_sfu_rooms: Vec<ActiveSfuRoomDto>,
}

/// Verified SFU conversation metadata returned by the single batch `ANY($2)` query (`HRK-W5-03`).
#[derive(Clone, PartialEq, Eq)]
pub struct ActiveSfuConversationMeta {
    pub conversation_id: Uuid,
    pub room_title: String,
    pub sframe_required: bool,
}

impl fmt::Debug for ActiveSfuConversationMeta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActiveSfuConversationMeta")
            .field("conversation_id", &self.conversation_id)
            .field("room_title", &"[REDACTED]")
            .field("sframe_required", &self.sframe_required)
            .finish()
    }
}

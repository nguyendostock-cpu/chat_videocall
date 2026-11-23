//! DTOs for `/api/v1/calls/ice-servers` and `/api/v1/calls/{call_id}/sfu-token` (`US-018`, `US-025`, `US-037`).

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

/// Response payload for `GET /api/v1/calls/ice-servers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IceServersResponse {
    pub ttl_secs: u64,
    pub ice_servers: Vec<IceServerEntry>,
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
}

/// Response payload for `POST /api/v1/calls/{call_id}/sfu-token` (`200 OK`, Zero-PII `Debug`).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct IssueSfuTokenResponse {
    pub room_id: String,
    pub sfu_endpoint: String,
    pub call_join_token: String,
    pub expires_in_secs: u64,
}

impl fmt::Debug for IssueSfuTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssueSfuTokenResponse")
            .field("room_id", &self.room_id)
            .field("sfu_endpoint", &self.sfu_endpoint)
            .field("call_join_token", &"[REDACTED]")
            .field("expires_in_secs", &self.expires_in_secs)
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
}

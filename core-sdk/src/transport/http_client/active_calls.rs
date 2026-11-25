//! Wave 5 Track C `GET /api/v1/calls/active` client & Zero-PII DTOs (`api-design.md` §3.2 F).

use std::fmt;

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::transport::TransportError;

use super::HttpClient;

/// Active 1-1 P2P call recovery metadata returned by `GET /api/v1/calls/active` (Zero-PII).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveP2pCallResponse {
    pub call_id: String,
    pub conversation_id: String,
    pub peer_user_id: String,
    pub peer_display_name: String,
    pub media_kind: String,
    pub role: String,
    pub phase: String,
    pub started_at_ms: i64,
    pub answered_at_ms: i64,
    #[serde(default)]
    pub grace_remaining_secs: u32,
}

impl fmt::Debug for ActiveP2pCallResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActiveP2pCallResponse")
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

/// Active SFU group room returned by `GET /api/v1/calls/active` for voluntary rejoin.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveSfuRoomResponse {
    pub room_id: String,
    pub conversation_id: String,
    pub room_title: String,
    pub participant_count: u32,
    #[serde(default)]
    pub sframe_required: bool,
}

impl fmt::Debug for ActiveSfuRoomResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActiveSfuRoomResponse")
            .field("room_id", &self.room_id)
            .field("conversation_id", &self.conversation_id)
            .field("room_title", &"[REDACTED]")
            .field("participant_count", &self.participant_count)
            .field("sframe_required", &self.sframe_required)
            .finish()
    }
}

/// Response payload for `GET /api/v1/calls/active` (`api-design.md` §3.2 F).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveCallsResponse {
    pub server_time_ms: i64,
    #[serde(default)]
    pub active_p2p_call: Option<ActiveP2pCallResponse>,
    #[serde(default)]
    pub active_sfu_rooms: Vec<ActiveSfuRoomResponse>,
}

impl HttpClient {
    /// `GET /api/v1/calls/active` — fetches active 1-1 P2P call recovery state and rejoinable SFU rooms.
    pub async fn get_active_calls(&self) -> Result<ActiveCallsResponse, TransportError> {
        self.send_json_authed(
            Method::GET,
            "/api/v1/calls/active",
            Option::<&()>::None,
            None,
        )
        .await
    }
}

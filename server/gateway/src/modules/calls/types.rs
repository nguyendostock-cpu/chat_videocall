//! DTOs for `GET /api/v1/calls/ice-servers` (`US-018`, `US-037`, `WP-14`).

use std::fmt;

use serde::Serialize;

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

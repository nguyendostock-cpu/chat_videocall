//! Phase 3 SFU configuration (`chat-sfu-node`, `ADR-009`, `WP-22`).

use std::fmt;

use crate::config::{optional_env, parse_bool_lookup, parse_first_lookup, parse_lookup};
use crate::error::AppError;
use crate::security::Redacted;

/// Default SFU activation flag (disabled on 2 GB Phase 1/2 VPS unless enabled).
pub const DEFAULT_SFU_ENABLED: bool = false;
/// Default SFU WebSocket signaling endpoint advertised in `CallUpgradeToSfu`.
pub const DEFAULT_SFU_SIGNALING_ENDPOINT: &str = "wss://chat.localhost/v1/ws";
/// Default announced public/local IP address for SFU ICE/UDP candidates.
pub const DEFAULT_SFU_ANNOUNCED_IP: &str = "127.0.0.1";
/// Minimum clamped SFU worker count (`1`).
pub const MIN_SFU_WORKER_COUNT: usize = 1;
/// Default SFU worker count (`2`) for 4 GB VPS.
pub const DEFAULT_SFU_WORKER_COUNT: usize = 2;
/// Maximum clamped SFU worker count (`4`).
pub const MAX_SFU_WORKER_COUNT: usize = 4;
/// Default maximum concurrent SFU rooms (`10`) for 4 GB VPS.
pub const DEFAULT_SFU_MAX_ROOMS: usize = 10;
/// Minimum clamped participants per SFU room (`3`).
pub const MIN_SFU_PARTICIPANTS_PER_ROOM: u16 = 3;
/// Default maximum participants per SFU room (`16`).
pub const DEFAULT_SFU_MAX_PARTICIPANTS_PER_ROOM: u16 = 16;
/// Maximum clamped participants per SFU room (`16`).
pub const MAX_SFU_PARTICIPANTS_PER_ROOM: u16 = 16;
/// Minimum clamped `CallJoinToken` TTL in seconds (`60s`).
pub const MIN_SFU_JOIN_TOKEN_TTL_SECS: u64 = 60;
/// Default `CallJoinToken` TTL in seconds (`300s`).
pub const DEFAULT_SFU_JOIN_TOKEN_TTL_SECS: u64 = 300;
/// Maximum clamped `CallJoinToken` TTL in seconds (`300s` = 5m).
pub const MAX_SFU_JOIN_TOKEN_TTL_SECS: u64 = 300;
/// Default idle timeout in seconds before closing an SFU room with `<= 1` peer (`60s`).
pub const DEFAULT_SFU_EMPTY_ROOM_TIMEOUT_SECS: u64 = 60;
/// Default inclusive start of SFU UDP RTP/SRTP media port range.
pub const DEFAULT_SFU_UDP_PORT_MIN: u16 = 40_000;
/// Default inclusive end of SFU UDP RTP/SRTP media port range.
pub const DEFAULT_SFU_UDP_PORT_MAX: u16 = 49_999;

/// Static configuration for the embedded pure-Rust `chat-sfu-node` SFU (`ADR-009`).
#[derive(Clone, PartialEq, Eq)]
pub struct SfuConfig {
    /// Enables group call SFU rooms and P2P-to-SFU upgrades (`SFU_ENABLED`).
    pub enabled: bool,
    /// Public signaling endpoint advertised to joining peers (`SFU_SIGNALING_ENDPOINT`).
    pub signaling_endpoint: String,
    /// Public/announced IPv4 or IPv6 address for UDP transport candidates (`SFU_ANNOUNCED_IP`).
    pub announced_ip: String,
    /// Worker pool size (`SFU_WORKER_COUNT`, clamped `1..=4`, default `2`).
    pub worker_count: usize,
    /// Maximum concurrent SFU rooms (`SFU_MAX_ROOMS`, default `10`).
    pub max_rooms: usize,
    /// Maximum participants per room (`SFU_MAX_PARTICIPANTS_PER_ROOM` | `SFU_MAX_PEERS_PER_ROOM`,
    /// clamped `3..=16`, default `16`).
    pub max_participants_per_room: u16,
    /// `CallJoinToken` lifetime (`SFU_JOIN_TOKEN_TTL_SECS`, clamped `60..=300`, default `300`).
    pub join_token_ttl_secs: u64,
    /// Empty room reap timeout (`SFU_EMPTY_ROOM_TIMEOUT_SECS`, default `60`).
    pub empty_room_timeout_secs: u64,
    /// Inclusive lower UDP media port (`SFU_UDP_PORT_MIN` | `SFU_UDP_MIN_PORT`, default `40000`).
    pub udp_port_min: u16,
    /// Inclusive upper UDP media port (`SFU_UDP_PORT_MAX` | `SFU_UDP_MAX_PORT`, default `49999`).
    pub udp_port_max: u16,
    /// Optional Zero-PII redacted SFU HMAC/signing secret (`SFU_SIGNING_SECRET`).
    pub signing_secret: Option<Redacted<String>>,
}

impl Default for SfuConfig {
    fn default() -> Self {
        Self {
            enabled: DEFAULT_SFU_ENABLED,
            signaling_endpoint: DEFAULT_SFU_SIGNALING_ENDPOINT.to_owned(),
            announced_ip: DEFAULT_SFU_ANNOUNCED_IP.to_owned(),
            worker_count: DEFAULT_SFU_WORKER_COUNT,
            max_rooms: DEFAULT_SFU_MAX_ROOMS,
            max_participants_per_room: DEFAULT_SFU_MAX_PARTICIPANTS_PER_ROOM,
            join_token_ttl_secs: DEFAULT_SFU_JOIN_TOKEN_TTL_SECS,
            empty_room_timeout_secs: DEFAULT_SFU_EMPTY_ROOM_TIMEOUT_SECS,
            udp_port_min: DEFAULT_SFU_UDP_PORT_MIN,
            udp_port_max: DEFAULT_SFU_UDP_PORT_MAX,
            signing_secret: None,
        }
    }
}

impl fmt::Debug for SfuConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SfuConfig")
            .field("enabled", &self.enabled)
            .field("signaling_endpoint", &self.signaling_endpoint)
            .field("announced_ip", &self.announced_ip)
            .field("worker_count", &self.worker_count)
            .field("max_rooms", &self.max_rooms)
            .field("max_participants_per_room", &self.max_participants_per_room)
            .field("join_token_ttl_secs", &self.join_token_ttl_secs)
            .field("empty_room_timeout_secs", &self.empty_room_timeout_secs)
            .field("udp_port_min", &self.udp_port_min)
            .field("udp_port_max", &self.udp_port_max)
            .field("signing_secret", &self.signing_secret)
            .finish()
    }
}

impl SfuConfig {
    /// Loads and validates SFU configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        Self::from_lookup(&optional_env)
    }

    /// Loads and validates SFU configuration using an injectable environment lookup closure.
    pub fn from_lookup<F>(lookup: &F) -> Result<Self, AppError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let cfg = Self {
            enabled: parse_bool_lookup(lookup, "SFU_ENABLED", DEFAULT_SFU_ENABLED),
            signaling_endpoint: lookup("SFU_SIGNALING_ENDPOINT")
                .unwrap_or_else(|| DEFAULT_SFU_SIGNALING_ENDPOINT.to_owned()),
            announced_ip: lookup("SFU_ANNOUNCED_IP")
                .unwrap_or_else(|| DEFAULT_SFU_ANNOUNCED_IP.to_owned()),
            worker_count: parse_lookup(lookup, "SFU_WORKER_COUNT", DEFAULT_SFU_WORKER_COUNT)?
                .clamp(MIN_SFU_WORKER_COUNT, MAX_SFU_WORKER_COUNT),
            max_rooms: parse_lookup(lookup, "SFU_MAX_ROOMS", DEFAULT_SFU_MAX_ROOMS)?,
            max_participants_per_room: parse_first_lookup(
                lookup,
                &["SFU_MAX_PARTICIPANTS_PER_ROOM", "SFU_MAX_PEERS_PER_ROOM"],
                DEFAULT_SFU_MAX_PARTICIPANTS_PER_ROOM,
            )?
            .clamp(MIN_SFU_PARTICIPANTS_PER_ROOM, MAX_SFU_PARTICIPANTS_PER_ROOM),
            join_token_ttl_secs: parse_lookup(
                lookup,
                "SFU_JOIN_TOKEN_TTL_SECS",
                DEFAULT_SFU_JOIN_TOKEN_TTL_SECS,
            )?
            .clamp(MIN_SFU_JOIN_TOKEN_TTL_SECS, MAX_SFU_JOIN_TOKEN_TTL_SECS),
            empty_room_timeout_secs: parse_lookup(
                lookup,
                "SFU_EMPTY_ROOM_TIMEOUT_SECS",
                DEFAULT_SFU_EMPTY_ROOM_TIMEOUT_SECS,
            )?,
            udp_port_min: parse_first_lookup(
                lookup,
                &["SFU_UDP_PORT_MIN", "SFU_UDP_MIN_PORT"],
                DEFAULT_SFU_UDP_PORT_MIN,
            )?,
            udp_port_max: parse_first_lookup(
                lookup,
                &["SFU_UDP_PORT_MAX", "SFU_UDP_MAX_PORT"],
                DEFAULT_SFU_UDP_PORT_MAX,
            )?,
            signing_secret: lookup("SFU_SIGNING_SECRET").map(Redacted::new),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validates port range ordering, room/worker bounds, and required endpoints.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.udp_port_min > self.udp_port_max {
            return Err(AppError::InvalidInput {
                message: format!(
                    "SFU udp_port_min ({}) must be <= udp_port_max ({})",
                    self.udp_port_min, self.udp_port_max
                ),
            });
        }
        if self.max_rooms == 0 {
            return Err(AppError::InvalidInput {
                message: "SFU max_rooms must be >= 1".to_owned(),
            });
        }
        if !(MIN_SFU_WORKER_COUNT..=MAX_SFU_WORKER_COUNT).contains(&self.worker_count) {
            return Err(AppError::InvalidInput {
                message: format!(
                    "SFU worker_count must be within {MIN_SFU_WORKER_COUNT}..={MAX_SFU_WORKER_COUNT}"
                ),
            });
        }
        if !(MIN_SFU_PARTICIPANTS_PER_ROOM..=MAX_SFU_PARTICIPANTS_PER_ROOM)
            .contains(&self.max_participants_per_room)
        {
            return Err(AppError::InvalidInput {
                message: format!(
                    "SFU max_participants_per_room must be within {MIN_SFU_PARTICIPANTS_PER_ROOM}..={MAX_SFU_PARTICIPANTS_PER_ROOM}"
                ),
            });
        }
        if !(MIN_SFU_JOIN_TOKEN_TTL_SECS..=MAX_SFU_JOIN_TOKEN_TTL_SECS)
            .contains(&self.join_token_ttl_secs)
        {
            return Err(AppError::InvalidInput {
                message: format!(
                    "SFU join_token_ttl_secs must be within {MIN_SFU_JOIN_TOKEN_TTL_SECS}..={MAX_SFU_JOIN_TOKEN_TTL_SECS}"
                ),
            });
        }
        if self.signaling_endpoint.trim().is_empty() || self.announced_ip.trim().is_empty() {
            return Err(AppError::InvalidInput {
                message: "SFU signaling_endpoint and announced_ip must not be empty".to_owned(),
            });
        }
        Ok(())
    }
}

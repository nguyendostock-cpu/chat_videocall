//! SFU room capacity, lifecycle states, worker pool, and empty-room reaper (`ADR-009`, `WP-23`).

mod control;
mod lifecycle;
mod media_actions;
mod peer_addr;
mod producer_close;
mod registry;
mod types;
mod workers;

use uuid::Uuid;

use crate::backend::SfuError;

pub use control::{
    CloseProducerParams, ConnectTransportParams, ConsumeParams, ConsumerTargetParams,
    CreateTransportParams, JoinRequestParams, MAX_SFU_CONTROL_JSON_BYTES, MediaKindParam,
    ProduceParams, SetLayersParams, encode_json, parse_json_or_default, parse_json_required,
};
pub use peer_addr::{is_forbidden_remote_ip, validate_remote_udp_addr};
pub use registry::SfuRoomRegistry;
pub use types::{PeerRoutesToDrop, PreparedTransportRequest};
pub use workers::{
    DEFAULT_SFU_WORKERS, MAX_SFU_WORKERS, MIN_SFU_WORKERS, RECONNECT_REASON_WORKER_RESTART,
    ReconnectMediaNotice, WorkerPool, WorkerSlot,
};

/// Default maximum concurrent rooms per 4 GB VPS SFU node (`ADR-009`).
pub const DEFAULT_MAX_ROOMS: usize = 10;
/// Minimum supported SFU room participant limit (`US-025`).
pub const MIN_PARTICIPANTS_PER_ROOM: u16 = 3;
/// Default maximum participants per SFU room (`US-025`).
pub const DEFAULT_MAX_PARTICIPANTS_PER_ROOM: u16 = 16;
/// Default idle timeout before closing a room with `<= 1` peer (`US-026`).
pub const DEFAULT_EMPTY_ROOM_TIMEOUT_SECS: u64 = 60;
/// Maximum jitter window for `ReconnectMedia` notifications (`US-025`).
pub const DEFAULT_RECONNECT_MAX_JITTER_MS: u32 = 2_500;
/// Maximum UDP transports a single peer may hold concurrently in one room (`SEC-G3-H02`).
pub const MAX_TRANSPORTS_PER_PEER: usize = 4;
/// Maximum producers a single peer may register concurrently in one room (`SEC-G3-H02`).
pub const MAX_PRODUCERS_PER_PEER: usize = 4;
/// Maximum consumers a single peer may register concurrently in one room (`SEC-G3-H02`).
pub const MAX_CONSUMERS_PER_PEER: usize = 64;
/// Revocation retention window (`>= MAX_CALL_JOIN_TOKEN_TTL_SECS (300s)` + `30s` skew, `SEC-G3-H01`).
pub const SFU_REVOCATION_TTL_SECS: i64 = 330;

/// Lifecycle phase of an allocated SFU room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomStateKind {
    Active,
    EmptySince(i64),
    Closing,
    Restarting,
}

/// Participant membership slot tracked by an SFU room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomParticipantSlot {
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub can_publish: bool,
    pub can_screen_share: bool,
    pub joined_at_unix_secs: i64,
    pub kicked: bool,
}

/// Capacity and timeout invariants enforced by `room/` management.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomCapacityPolicy {
    pub max_rooms: usize,
    pub max_participants_per_room: u16,
    pub empty_room_timeout_secs: u64,
}

impl Default for RoomCapacityPolicy {
    fn default() -> Self {
        Self {
            max_rooms: DEFAULT_MAX_ROOMS,
            max_participants_per_room: DEFAULT_MAX_PARTICIPANTS_PER_ROOM,
            empty_room_timeout_secs: DEFAULT_EMPTY_ROOM_TIMEOUT_SECS,
        }
    }
}

impl RoomCapacityPolicy {
    /// Validates room capacity bounds (`max_rooms >= 1`, `3..=16` participants).
    pub fn validate(self) -> Result<(), SfuError> {
        if self.max_rooms == 0 {
            return Err(SfuError::InvalidInput {
                message: "max_rooms must be >= 1".to_owned(),
            });
        }
        if !(MIN_PARTICIPANTS_PER_ROOM..=DEFAULT_MAX_PARTICIPANTS_PER_ROOM)
            .contains(&self.max_participants_per_room)
        {
            return Err(SfuError::InvalidInput {
                message: format!(
                    "max_participants_per_room must be within {MIN_PARTICIPANTS_PER_ROOM}..={DEFAULT_MAX_PARTICIPANTS_PER_ROOM}"
                ),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

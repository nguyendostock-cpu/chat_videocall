//! Async `SfuMediaBackend` trait boundary isolating SFU routing from gateway signaling (`ADR-009`).

use std::fmt;

use async_trait::async_trait;
use uuid::Uuid;

mod control_dispatch;
mod error;
mod router_backend;
mod router_options;
mod types;

pub use error::SfuError;
pub use router_backend::SfuRouterBackend;
pub use router_options::SfuRouterOptions;
pub use types::{
    SfuControlAction, SfuControlEnvelope, SfuControlOutcome, SfuEmittedEvent, SfuEventKind,
    SfuHealthStatus, SfuLayerSelection, SfuRoomSpec, SfuRoomSummary,
};

/// Boundary trait isolating SFU room/RTP routing from gateway signaling (`ADR-009`).
#[async_trait]
pub trait SfuMediaBackend: Send + Sync + fmt::Debug {
    /// Checks whether workers are ready to accept new rooms and media packets.
    async fn health_check(&self) -> Result<SfuHealthStatus, SfuError>;

    /// Allocates a room bounded by node max rooms and participant capacity (`<= 16`).
    async fn allocate_room(&self, spec: SfuRoomSpec) -> Result<SfuRoomSummary, SfuError>;

    /// Executes one `SfuControlRequest` action for an authenticated participant.
    async fn handle_control(&self, cmd: SfuControlEnvelope) -> Result<SfuControlOutcome, SfuError>;

    /// Immediately evicts a kicked participant (`<= 3s` SLA) and blocks reconnect.
    async fn kick_participant(
        &self,
        room_id: &str,
        user_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError>;

    /// Closes an active room and releases all associated UDP transports.
    async fn close_room(&self, room_id: &str) -> Result<(), SfuError>;

    /// Reaps rooms that have stayed at `<= 1` participant past `empty_timeout_secs` (`60s`).
    async fn reap_empty_rooms(
        &self,
        now_unix_secs: i64,
        empty_timeout_secs: u64,
    ) -> Result<Vec<String>, SfuError>;

    /// Lists active SFU room summaries for admin stats and observability.
    async fn list_rooms(&self) -> Result<Vec<SfuRoomSummary>, SfuError>;

    /// Returns `true` if `user_id` is within the post-kick revocation window (`>= 300s`)
    /// for `conversation_id`, persisting across empty-room reaps (`SEC-G3-H01`).
    fn is_member_revoked(
        &self,
        _conversation_id: Uuid,
        _user_id: Uuid,
        _now_unix_secs: i64,
    ) -> bool {
        false
    }

    /// Immediately disconnects a revoked `(user_id, device_id)` session from all active SFU rooms
    /// and tears down its UDP sockets/routes (`SEC-G3-M01`).
    async fn evict_device_session(
        &self,
        _user_id: Uuid,
        _device_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        Ok(Vec::new())
    }

    /// Removes an abruptly disconnected `(user_id, device_id)` from all active SFU rooms and tears
    /// down its UDP sockets/routes without recording a permanent device revocation (`HRK-G3-P3-01`).
    async fn disconnect_device_session(
        &self,
        user_id: Uuid,
        device_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        self.evict_device_session(user_id, device_id).await
    }
}

#[cfg(test)]
mod tests;

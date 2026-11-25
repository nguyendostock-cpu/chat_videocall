//! Pure read-only active call snapshot queries for `GET /api/v1/calls/active` (`BLK-W5-03`, `HRK-W5-03`).
//!
//! Zero writes to [`CallRegistry`] or [`super::SfuUpgradeRegistry`]; zero SDP/ICE fields exposed.

use uuid::Uuid;

use crate::push::CallPushMediaKind;

use super::CallSignalingManager;
use super::domain::CallRegistry;
use super::types::CallPhase;

/// Participant role of the requesting device in an active 1-1 P2P call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveP2pRole {
    Caller,
    Callee,
}

impl ActiveP2pRole {
    /// Canonical wire string (`"CALLER"` | `"CALLEE"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Caller => "CALLER",
            Self::Callee => "CALLEE",
        }
    }
}

/// Active 1-1 P2P recovery phase exposed on `GET /api/v1/calls/active`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveP2pPhase {
    Active,
    Reconnecting,
}

impl ActiveP2pPhase {
    /// Canonical wire string (`"ACTIVE"` | `"RECONNECTING"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Reconnecting => "RECONNECTING",
        }
    }
}

/// Read-only Zero-PII snapshot of an active 1-1 P2P call belonging to `(user_id, device_id)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveP2pSnapshot {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub peer_user_id: Uuid,
    pub media_kind: CallPushMediaKind,
    pub role: ActiveP2pRole,
    pub phase: ActiveP2pPhase,
    pub started_at_ms: i64,
    pub answered_at_ms: i64,
    pub grace_remaining_secs: u32,
}

/// RAM-filtered SFU room candidate awaiting single-batch `conversation_members` verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateSfuRoom {
    pub room_id: String,
    pub conversation_id: Uuid,
    pub participant_count: usize,
}

/// Combined read-only RAM snapshot returned by [`CallSignalingManager::snapshot_active_calls`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveCallsSnapshot {
    pub active_p2p_call: Option<ActiveP2pSnapshot>,
    pub candidate_sfu_rooms: Vec<CandidateSfuRoom>,
}

impl CallRegistry {
    /// Pure read-only lookup of an `Active` 1-1 P2P call strictly matching `(user_id, device_id)`.
    #[must_use]
    pub fn snapshot_active_p2p_for_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        now_ms: i64,
        grace_window_ms: i64,
    ) -> Option<ActiveP2pSnapshot> {
        if device_id.is_nil() {
            return None;
        }
        let call_id = self.by_user.get(&user_id)?;
        let session = self.by_call_id.get(call_id)?;
        if session.phase != CallPhase::Active {
            return None;
        }
        let (role, peer_user_id) =
            if session.caller_user_id == user_id && session.caller_device_id == device_id {
                (ActiveP2pRole::Caller, session.callee_user_id)
            } else if session.callee_user_id == user_id
                && session.callee_winning_device_id == Some(device_id)
            {
                (ActiveP2pRole::Callee, session.caller_user_id)
            } else {
                return None;
            };

        let (phase, grace_remaining_secs) = match session.reconnecting_since_ms {
            Some(since_ms) if session.reconnecting_device.is_some() => {
                let elapsed_ms = now_ms.saturating_sub(since_ms).max(0);
                let remaining_ms = grace_window_ms.max(0).saturating_sub(elapsed_ms).max(0);
                let secs = u32::try_from(remaining_ms.saturating_add(999) / 1_000).unwrap_or(0);
                (ActiveP2pPhase::Reconnecting, secs)
            }
            _ => (ActiveP2pPhase::Active, 0),
        };

        Some(ActiveP2pSnapshot {
            call_id: session.call_id.clone(),
            conversation_id: session.conversation_id,
            peer_user_id,
            media_kind: session.media_kind,
            role,
            phase,
            started_at_ms: session.created_at_ms,
            answered_at_ms: session.answered_at_ms.unwrap_or(session.created_at_ms),
            grace_remaining_secs,
        })
    }
}

impl CallSignalingManager {
    /// Pure read-only RAM query returning active 1-1 P2P call metadata (strictly for
    /// `(user_id, device_id)`) and non-empty, non-kicked, non-revoked SFU room candidates.
    #[must_use]
    pub fn snapshot_active_calls(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        grace_window_ms: i64,
    ) -> ActiveCallsSnapshot {
        let now_ms = self.deps.clock.now_unix_millis();
        let now_unix_secs = self.deps.clock.now_unix_secs();
        let active_p2p_call = self.lock_registry().snapshot_active_p2p_for_device(
            user_id,
            device_id,
            now_ms,
            grace_window_ms,
        );
        let mut candidate_sfu_rooms = self.lock_sfu_registry().list_candidate_rooms_for_user(
            user_id,
            device_id,
            now_unix_secs,
        );
        if let Some(ref backend) = self.sfu.deps.backend {
            candidate_sfu_rooms.retain(|room| {
                !backend.is_member_revoked(room.conversation_id, user_id, now_unix_secs)
            });
        }
        ActiveCallsSnapshot {
            active_p2p_call,
            candidate_sfu_rooms,
        }
    }
}

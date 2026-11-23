//! Thread-safe runtime holder for Phase 3 SFU session, room membership, and kick locks.

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::sfu::{
    DirectSfuJoinInput, ScreenShareStateMachine, SfuControlActionKind, SfuSessionEffect,
    SfuSessionManager, SfuSessionPhase, SfuViewportProfile, ViewportController,
};
use crate::transport::CoreErrorCode as TransportErrorCode;

use super::error::{CoreError, CoreErrorCode};
use super::sfu_media_sync::SfuMediaTransportState;
use super::sfu_upgrade_state::PendingUpgradeWaiter;
pub(super) use super::sfu_upgrade_state::UpgradeToSfuCtx;

#[derive(Debug, Default)]
pub(super) struct SfuEventOutcome {
    pub(super) room_matched: bool,
    pub(super) p2p_call_id: Option<String>,
    pub(super) local_kicked: bool,
}

/// Thread-safe holder for [`SfuSessionManager`], [`ViewportController`], and [`ScreenShareStateMachine`].
pub(super) struct SfuRuntimeState {
    pub(super) manager: Mutex<SfuSessionManager>,
    pub(super) viewport: Mutex<Option<ViewportController>>,
    pub(super) screen_share: Mutex<Option<ScreenShareStateMachine>>,
    pub(super) known_producers: Mutex<HashSet<String>>,
    pub(super) media_state: Mutex<SfuMediaTransportState>,
    pub(super) media_sync_lock: tokio::sync::Mutex<()>,
    pub(super) kicked_rooms: Mutex<HashSet<String>>,
    pub(super) pending_upgrade: Mutex<Option<PendingUpgradeWaiter>>,
    pub(super) active_p2p_call_id: Mutex<Option<String>>,
    pub(super) viewport_generation: AtomicU64,
}

impl Default for SfuRuntimeState {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SfuRuntimeState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SfuRuntimeState")
            .field("has_open_room", &self.has_open_room())
            .field("active_room_id", &self.active_room_id())
            .finish_non_exhaustive()
    }
}

impl SfuRuntimeState {
    #[must_use]
    pub(super) fn new() -> Self {
        Self {
            manager: Mutex::new(SfuSessionManager::new("", "")),
            viewport: Mutex::new(None),
            screen_share: Mutex::new(None),
            known_producers: Mutex::new(HashSet::new()),
            media_state: Mutex::new(SfuMediaTransportState::default()),
            media_sync_lock: tokio::sync::Mutex::new(()),
            kicked_rooms: Mutex::new(HashSet::new()),
            pending_upgrade: Mutex::new(None),
            active_p2p_call_id: Mutex::new(None),
            viewport_generation: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub(super) fn has_open_room(&self) -> bool {
        self.manager.lock().is_ok_and(|g| g.is_room_open())
    }

    #[must_use]
    pub(super) fn active_room_id(&self) -> Option<String> {
        self.manager
            .lock()
            .ok()
            .and_then(|g| g.descriptor().map(|d| d.room_id.clone()))
    }

    #[must_use]
    pub(super) fn has_matching_room(&self, room_id: &str) -> bool {
        self.active_room_id().as_deref() == Some(room_id)
    }

    #[must_use]
    pub(super) fn is_reconnecting_room(&self, room_id: &str) -> bool {
        self.manager.lock().is_ok_and(|g| {
            g.phase() == SfuSessionPhase::ReconnectingMedia
                && g.descriptor().is_some_and(|d| d.room_id == room_id)
        })
    }

    #[must_use]
    pub(super) fn cached_recv_transport_id(&self) -> Option<String> {
        self.media_state
            .lock()
            .ok()
            .and_then(|g| g.recv_transport.as_ref().map(|t| t.transport_id.clone()))
    }

    #[must_use]
    pub(super) fn cached_recv_transport_json(&self) -> Option<String> {
        self.media_state
            .lock()
            .ok()
            .and_then(|g| g.recv_transport.as_ref().map(|t| t.json_result.clone()))
    }

    #[must_use]
    pub(super) fn cached_consumer_json(&self, producer_id: &str) -> Option<String> {
        self.media_state.lock().ok().and_then(|g| {
            g.consumers_by_producer
                .get(producer_id)
                .map(|c| c.json_result.clone())
        })
    }

    #[must_use]
    pub(super) fn is_kicked_room(&self, room_id: &str) -> bool {
        let recorded = self.kicked_rooms.lock().is_ok_and(|g| g.contains(room_id));
        let in_mgr = self
            .manager
            .lock()
            .is_ok_and(|g| g.is_kicked() && g.descriptor().is_some_and(|d| d.room_id == room_id));
        recorded || in_mgr
    }

    #[must_use]
    pub(super) fn has_pending_upgrade_for(&self, call_id: &str) -> bool {
        self.pending_upgrade
            .lock()
            .is_ok_and(|g| g.as_ref().is_some_and(|w| w.p2p_call_id == call_id))
    }

    pub(super) fn reset_all(&self) {
        self.viewport_generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut g) = self.manager.lock() {
            *g = SfuSessionManager::new("", "");
        }
        self.clear_room_controllers();
        if let Ok(mut g) = self.kicked_rooms.lock() {
            g.clear();
        }
        if let Ok(mut g) = self.active_p2p_call_id.lock() {
            *g = None;
        }
        if let Ok(mut g) = self.pending_upgrade.lock()
            && let Some(waiter) = g.take()
        {
            // Caller may already have dropped its oneshot receiver.
            let _ = waiter
                .tx
                .send(Err(CoreError::from_code(CoreErrorCode::ServiceUnavailable)));
        }
    }

    pub(super) fn ensure_can_join_conversation(&self, conv_id: &str) -> Result<(), CoreError> {
        let inferred_room = format!("sfu-{}", conv_id.trim());
        if self.is_kicked_room(&inferred_room) || self.is_kicked_room(conv_id.trim()) {
            return Err(CoreError::from_code(CoreErrorCode::Forbidden));
        }
        if self.has_open_room() {
            return Err(CoreError::from_code(CoreErrorCode::Conflict));
        }
        Ok(())
    }

    pub(super) fn join_group_room(
        &self,
        local_user_id: &str,
        local_device_id: &str,
        input: DirectSfuJoinInput,
        profile: SfuViewportProfile,
        now_ms: i64,
    ) -> Result<(), CoreError> {
        if self.is_kicked_room(&input.room_id) {
            return Err(CoreError::from_code(CoreErrorCode::Forbidden));
        }
        let room_id = input.room_id.clone();
        {
            let mut mgr = self
                .manager
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            if matches!(mgr.phase(), SfuSessionPhase::Idle | SfuSessionPhase::Ended) {
                *mgr = SfuSessionManager::new(local_user_id, local_device_id);
            }
            let _effects = mgr.join_group_call(input, now_ms)?;
        }
        if let Ok(mut g) = self.active_p2p_call_id.lock() {
            *g = None;
        }
        self.init_room_controllers(&room_id, &room_id, profile);
        Ok(())
    }

    pub(super) fn build_control_request(
        &self,
        room_id: &str,
        action: SfuControlActionKind,
        json_params: &[u8],
        now_ms: i64,
    ) -> Result<proto::SfuControlRequest, CoreError> {
        if self.is_kicked_room(room_id) {
            return Err(CoreError::from_code(CoreErrorCode::Forbidden));
        }
        let mgr = self
            .manager
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        if mgr.descriptor().map(|d| d.room_id.as_str()) != Some(room_id) {
            return Err(CoreError::from_code(CoreErrorCode::Conflict));
        }
        Ok(mgr.build_control_request(action, json_params.to_vec(), now_ms)?)
    }

    pub(super) fn on_control_error(
        &self,
        room_id: &str,
        code: TransportErrorCode,
        detail: &str,
    ) -> bool {
        let Ok(mut mgr) = self.manager.lock() else {
            return false;
        };
        let Ok(effects) = mgr.on_sfu_control_error(room_id, code, detail) else {
            return false;
        };
        let rolled_back = effects
            .iter()
            .any(|e| matches!(e, SfuSessionEffect::UpgradeRolledBackToP2p { .. }));
        drop(mgr);
        if rolled_back {
            self.clear_room_controllers();
        }
        rolled_back
    }

    pub(super) fn leave_room(
        &self,
        room_id: &str,
    ) -> Result<Option<proto::SfuControlRequest>, CoreError> {
        if !self.has_matching_room(room_id) {
            return Err(CoreError::from_code(CoreErrorCode::Conflict));
        }
        let req = {
            let mut mgr = self
                .manager
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            extract_first_wire(mgr.leave()).and_then(|w| match w.body {
                Some(wire_payload::Body::SfuControlRequest(r)) => Some(r),
                _ => None,
            })
        };
        if let Ok(mut g) = self.active_p2p_call_id.lock() {
            *g = None;
        }
        self.clear_room_controllers();
        Ok(req)
    }
}

pub(super) fn extract_first_wire(effects: Vec<SfuSessionEffect>) -> Option<proto::WirePayload> {
    effects.into_iter().find_map(|eff| match eff {
        SfuSessionEffect::SendWireSignal(wire) => Some(*wire),
        _ => None,
    })
}

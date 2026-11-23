//! Thread-safe runtime holder for Phase 3 SFU session, Make-Before-Break upgrade, and kick locks.

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use tokio::sync::oneshot;

use crate::secrets::SecretString;
use crate::sfu::{
    DirectSfuJoinInput, MakeBeforeBreakUpgradeInput, ScreenShareStateMachine, SfuControlActionKind,
    SfuSessionEffect, SfuSessionManager, SfuSessionPhase, SfuViewportProfile, ViewportController,
};
use crate::transport::CoreErrorCode as TransportErrorCode;

use super::dto_calls::SfuJoinInfoDto;
use super::error::{CoreError, CoreErrorCode};

struct PendingUpgradeWaiter {
    p2p_call_id: String,
    tx: oneshot::Sender<Result<SfuJoinInfoDto, CoreError>>,
}

#[derive(Debug, Default)]
pub(super) struct SfuEventOutcome {
    pub(super) room_matched: bool,
    pub(super) p2p_call_id: Option<String>,
    pub(super) local_kicked: bool,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct UpgradeToSfuCtx<'a> {
    pub(super) local_user_id: &'a str,
    pub(super) local_device_id: &'a str,
    pub(super) peer_hint: &'a str,
    pub(super) profile: SfuViewportProfile,
    pub(super) expires_in_secs: u64,
    pub(super) now_ms: i64,
}

/// Thread-safe holder for [`SfuSessionManager`], [`ViewportController`], and [`ScreenShareStateMachine`].
pub(super) struct SfuRuntimeState {
    pub(super) manager: Mutex<SfuSessionManager>,
    pub(super) viewport: Mutex<Option<ViewportController>>,
    pub(super) screen_share: Mutex<Option<ScreenShareStateMachine>>,
    pub(super) known_producers: Mutex<HashSet<String>>,
    pub(super) kicked_rooms: Mutex<HashSet<String>>,
    pending_upgrade: Mutex<Option<PendingUpgradeWaiter>>,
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

    pub(super) fn prepare_p2p_upgrade_invite(
        &self,
        call_id: &str,
        local_user_id: &str,
        local_device_id: &str,
        peer_user_id: &str,
        invite_user_ids: Vec<String>,
        now_ms: i64,
    ) -> Result<
        (
            proto::WirePayload,
            oneshot::Receiver<Result<SfuJoinInfoDto, CoreError>>,
        ),
        CoreError,
    > {
        if self.has_open_room() {
            return Err(CoreError::from_code(CoreErrorCode::Conflict));
        }
        let payload = {
            let mut mgr = self
                .manager
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            if matches!(mgr.phase(), SfuSessionPhase::Idle | SfuSessionPhase::Ended) {
                *mgr = SfuSessionManager::new(local_user_id, local_device_id);
                let peer = if peer_user_id.trim().is_empty() {
                    "peer"
                } else {
                    peer_user_id.trim()
                };
                mgr.attach_active_p2p_call(call_id, peer)?;
            }
            let effects = mgr.invite_third_party(call_id, invite_user_ids, now_ms)?;
            extract_first_wire(effects)
                .ok_or_else(|| CoreError::from_code(CoreErrorCode::Internal))?
        };
        let (tx, rx) = oneshot::channel();
        if let Ok(mut g) = self.pending_upgrade.lock() {
            *g = Some(PendingUpgradeWaiter {
                p2p_call_id: call_id.to_owned(),
                tx,
            });
        }
        if let Ok(mut g) = self.active_p2p_call_id.lock() {
            *g = Some(call_id.to_owned());
        }
        Ok((payload, rx))
    }

    pub(super) fn fail_pending_upgrade(&self, call_id: &str, reason: &str, err: CoreError) {
        if let Ok(mut mgr) = self.manager.lock() {
            match mgr.phase() {
                SfuSessionPhase::AwaitingThirdPartyAccept => {
                    let _ = mgr.on_third_party_invite_rejected(call_id, reason);
                }
                SfuSessionPhase::UpgradingFromP2p => {
                    if let Some(room_id) = mgr.descriptor().map(|d| d.room_id.clone()) {
                        let _ = mgr.on_sfu_control_error(&room_id, err.code.to_transport(), reason);
                    }
                }
                _ => {}
            }
        }
        if let Ok(mut g) = self.pending_upgrade.lock()
            && g.as_ref().is_some_and(|w| w.p2p_call_id == call_id)
            && let Some(waiter) = g.take()
        {
            let _ = waiter.tx.send(Err(err));
        }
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
            let _ = mgr.join_group_call(input, now_ms)?;
        }
        if let Ok(mut g) = self.active_p2p_call_id.lock() {
            *g = None;
        }
        self.init_room_controllers(&room_id, &room_id, profile);
        Ok(())
    }

    pub(super) fn apply_upgrade_to_sfu(
        &self,
        ctx: UpgradeToSfuCtx<'_>,
        msg: &proto::CallUpgradeToSfu,
    ) -> Result<SfuJoinInfoDto, CoreError> {
        if self.is_kicked_room(&msg.room_id) {
            return Err(CoreError::from_code(CoreErrorCode::Forbidden));
        }
        {
            let mut mgr = self
                .manager
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            if matches!(mgr.phase(), SfuSessionPhase::Idle | SfuSessionPhase::Ended) {
                *mgr = SfuSessionManager::new(ctx.local_user_id, ctx.local_device_id);
                let peer = if ctx.peer_hint.trim().is_empty() {
                    "peer"
                } else {
                    ctx.peer_hint.trim()
                };
                mgr.attach_active_p2p_call(&msg.call_id, peer)?;
            }
            let _ = mgr.begin_make_before_break_upgrade(
                MakeBeforeBreakUpgradeInput {
                    call_id: msg.call_id.clone(),
                    room_id: msg.room_id.clone(),
                    signaling_endpoint: msg.sfu_signaling_endpoint.clone(),
                    call_join_token: SecretString::new(msg.call_join_token.clone()),
                    expires_in_secs: ctx.expires_in_secs,
                    can_publish: true,
                    can_screen_share: true,
                    participant_user_ids: msg.participant_user_ids.clone(),
                },
                ctx.now_ms,
            )?;
        }
        if let Ok(mut g) = self.active_p2p_call_id.lock() {
            *g = Some(msg.call_id.clone());
        }
        self.init_room_controllers(&msg.call_id, &msg.room_id, ctx.profile);
        let dto = SfuJoinInfoDto {
            call_id: msg.call_id.clone(),
            room_id: msg.room_id.clone(),
            sfu_endpoint: msg.sfu_signaling_endpoint.clone(),
            call_join_token: msg.call_join_token.clone(),
            expires_in_secs: ctx.expires_in_secs,
            participant_user_ids: msg.participant_user_ids.clone(),
            can_publish: true,
            can_screen_share: true,
        };
        if let Ok(mut g) = self.pending_upgrade.lock()
            && g.as_ref().is_some_and(|w| w.p2p_call_id == msg.call_id)
            && let Some(waiter) = g.take()
        {
            let _ = waiter.tx.send(Ok(dto.clone()));
        }
        Ok(dto)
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

fn extract_first_wire(effects: Vec<SfuSessionEffect>) -> Option<proto::WirePayload> {
    effects.into_iter().find_map(|eff| match eff {
        SfuSessionEffect::SendWireSignal(wire) => Some(*wire),
        _ => None,
    })
}

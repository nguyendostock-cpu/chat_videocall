//! Thread-safe runtime holder for `CallFsm` and `IceServerCache` (`WP-19b`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::call_fsm::{
    CallCommand, CallEffect, CallEndReason, CallFsm, CallFsmError, CallMediaKind, CallState,
    IceServerCache, IceServerEntry,
};
use crate::transport::{IceServerResponse, IceServersResponse};

use super::dto_calls::{CallMediaKindDto, CallMediaStateDto, IceServerDto, IceServersConfigDto};
use super::error::{CoreError, CoreErrorCode};
use super::sfu_state::SfuRuntimeState;

/// Holds the active 1-1 P2P [`CallFsm`], [`IceServerCache`], and Phase 3 [`SfuRuntimeState`].
#[derive(Debug, Default)]
pub(super) struct CallRuntimeState {
    fsm: Mutex<CallFsm>,
    ice_cache: Mutex<IceServerCache>,
    sfu: SfuRuntimeState,
    announced_sfu_rooms_non_empty: AtomicBool,
}

impl CallRuntimeState {
    #[must_use]
    pub(super) fn new() -> Self {
        Self {
            fsm: Mutex::new(CallFsm::new()),
            ice_cache: Mutex::new(IceServerCache::new()),
            sfu: SfuRuntimeState::new(),
            announced_sfu_rooms_non_empty: AtomicBool::new(false),
        }
    }

    #[must_use]
    pub(super) const fn sfu(&self) -> &SfuRuntimeState {
        &self.sfu
    }

    #[must_use]
    pub(super) fn has_active_call(&self) -> bool {
        self.fsm.lock().is_ok_and(|g| g.has_active_call()) || self.sfu.has_open_room()
    }

    #[must_use]
    pub(super) fn current_state(&self) -> CallState {
        self.fsm.lock().map_or(CallState::Idle, |g| g.state())
    }

    #[must_use]
    pub(super) fn is_incoming_ringing_for(&self, call_id: &str) -> bool {
        self.fsm.lock().is_ok_and(|g| {
            g.state() == CallState::IncomingRinging
                && g.session().is_some_and(|s| s.call_id == call_id)
        })
    }

    #[must_use]
    pub(super) fn is_local_device_winning(&self, call_id: &str, winning_device_id: &str) -> bool {
        if winning_device_id.is_empty() {
            return false;
        }
        self.fsm.lock().is_ok_and(|g| {
            g.session().is_some_and(|s| {
                s.call_id == call_id
                    && !s.local_device_id.is_empty()
                    && s.local_device_id == winning_device_id
            })
        })
    }

    pub(super) fn update_remote_user_id_if_placeholder(&self, call_id: &str, caller_user_id: &str) {
        if let Ok(mut guard) = self.fsm.lock() {
            guard.update_remote_user_id_if_placeholder(call_id, caller_user_id);
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(super) fn remote_user_id(&self) -> Option<String> {
        self.fsm
            .lock()
            .ok()
            .and_then(|g| g.session().map(|s| s.remote_user_id.clone()))
    }

    pub(super) fn handle_command(&self, cmd: CallCommand) -> Result<Vec<CallEffect>, CoreError> {
        let mut guard = self
            .fsm
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        guard.handle(cmd).map_err(|e| map_fsm_error(&e))
    }

    pub(super) fn apply_media_state_with_fallback(
        &self,
        call_id: String,
        state: CallMediaStateDto,
    ) -> Result<Vec<CallEffect>, CoreError> {
        let mut guard = self
            .fsm
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        let mut effects = guard
            .handle(CallCommand::UpdateLocalMediaState {
                call_id,
                mic_muted: state.mic_muted,
                camera_enabled: state.camera_enabled,
                screen_share_active: state.screen_share_active,
            })
            .map_err(|e| map_fsm_error(&e))?;
        if guard.media_state().audio_first_fallback_active != state.audio_first_fallback_active {
            effects = guard.apply_audio_first_fallback(state.audio_first_fallback_active);
        }
        Ok(effects)
    }

    pub(super) fn ensure_live_call(&self, call_id: &str) -> Result<(), CoreError> {
        let guard = self
            .fsm
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        if !guard.has_active_call() {
            return Err(CoreError::from_code(CoreErrorCode::Conflict));
        }
        match guard.session() {
            Some(s) if s.call_id == call_id => Ok(()),
            _ => Err(CoreError::from_code(CoreErrorCode::Conflict)),
        }
    }

    /// Returns `(valid_cached_dto, needs_proactive_refresh)` at `now_ms`.
    pub(super) fn inspect_ice_cache(
        &self,
        now_ms: i64,
    ) -> Result<(Option<IceServersConfigDto>, bool), CoreError> {
        let guard = self
            .ice_cache
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        let needs_refresh = guard.needs_refresh(now_ms);
        let valid = guard.get_valid(now_ms).and_then(|servers| {
            let snap = guard.snapshot()?;
            let remaining_ms = snap.expires_at_ms.saturating_sub(now_ms).max(0);
            let remaining_secs = u64::try_from(remaining_ms / 1_000).unwrap_or(0);
            Some(IceServersConfigDto {
                ttl_secs: remaining_secs.max(1).min(snap.ttl_secs),
                ice_servers: servers.iter().map(entry_to_dto).collect(),
            })
        });
        Ok((valid, needs_refresh))
    }

    pub(super) fn store_ice_servers(
        &self,
        resp: IceServersResponse,
        now_ms: i64,
    ) -> Result<IceServersConfigDto, CoreError> {
        let entries: Vec<IceServerEntry> = resp
            .ice_servers
            .into_iter()
            .map(response_to_entry)
            .collect();
        let dto = IceServersConfigDto {
            ttl_secs: resp.ttl_secs,
            ice_servers: entries.iter().map(entry_to_dto).collect(),
        };
        let mut guard = self
            .ice_cache
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        guard.store(entries, resp.ttl_secs, now_ms);
        Ok(dto)
    }

    pub(super) fn clear_ice_cache(&self) {
        if let Ok(mut guard) = self.ice_cache.lock() {
            guard.clear();
        }
    }

    #[must_use]
    pub(super) fn active_p2p_conversation_id(&self, call_id: &str) -> Option<String> {
        self.fsm.lock().ok().and_then(|g| {
            g.session()
                .filter(|s| s.call_id == call_id)
                .map(|s| s.conversation_id.clone())
        })
    }

    pub(super) fn active_p2p_peer(&self, call_id: &str) -> Result<(String, CallState), CoreError> {
        let guard = self
            .fsm
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        let Some(session) = guard.session() else {
            return Err(CoreError::from_code(CoreErrorCode::Conflict));
        };
        if session.call_id != call_id {
            return Err(CoreError::from_code(CoreErrorCode::Conflict));
        }
        Ok((session.remote_user_id.clone(), guard.state()))
    }

    #[must_use]
    pub(super) fn active_fsm_call_id(&self) -> Option<String> {
        self.fsm.lock().ok().and_then(|g| {
            g.has_active_call()
                .then(|| g.session().map(|s| s.call_id.clone()))
                .flatten()
        })
    }

    pub(super) fn fail_fsm_sfu_upgrade(&self, room_id: &str, reason: &str, now_ms: i64) {
        if let Ok(mut guard) = self.fsm.lock()
            && guard.state() == CallState::UpgradingToSfu
            && guard.sfu_room_id() == Some(room_id)
            && let Some(call_id) = guard.session().map(|s| s.call_id.clone())
        {
            let _ = guard.handle(CallCommand::FailSfuUpgrade {
                call_id,
                room_id: room_id.to_owned(),
                reason: reason.to_owned(),
                now_ms,
            });
        }
    }

    pub(super) fn end_fsm_sfu_if_active(&self, room_id: &str, reason: CallEndReason, now_ms: i64) {
        if let Ok(mut guard) = self.fsm.lock()
            && matches!(
                guard.state(),
                CallState::UpgradingToSfu | CallState::ActiveSfu
            )
            && guard.sfu_room_id() == Some(room_id)
            && let Some(call_id) = guard.session().map(|s| s.call_id.clone())
        {
            let _ = guard.handle(CallCommand::Hangup {
                call_id,
                reason,
                now_ms,
            });
        }
    }

    /// Returns `true` when `ACTIVE_SFU_ROOM_AVAILABLE` should be emitted (either non-empty
    /// candidate rooms exist, or the set transitioned from non-empty to empty to dismiss banners).
    #[must_use]
    pub(super) fn should_emit_sfu_rooms_update(&self, is_non_empty: bool) -> bool {
        let was_non_empty = self
            .announced_sfu_rooms_non_empty
            .swap(is_non_empty, Ordering::AcqRel);
        is_non_empty || was_non_empty
    }

    pub(super) fn reset_all(&self) {
        if let Ok(mut guard) = self.fsm.lock() {
            guard.reset();
        }
        if let Ok(mut guard) = self.ice_cache.lock() {
            guard.clear();
        }
        self.sfu.reset_all();
        self.announced_sfu_rooms_non_empty
            .store(false, Ordering::Release);
    }
}

#[must_use]
pub(super) const fn to_fsm_media_kind(kind: CallMediaKindDto) -> CallMediaKind {
    match kind {
        CallMediaKindDto::Audio => CallMediaKind::Audio,
        CallMediaKindDto::Video => CallMediaKind::Video,
    }
}

#[must_use]
pub(super) const fn media_kind_wire_str(kind: CallMediaKind) -> &'static str {
    match kind {
        CallMediaKind::Audio => "AUDIO",
        CallMediaKind::Video => "VIDEO",
    }
}

#[must_use]
fn map_fsm_error(err: &CallFsmError) -> CoreError {
    match err {
        CallFsmError::InvalidInput(_) => CoreError::invalid_input("error.common.invalid_input"),
        CallFsmError::InvalidTransition { .. } | CallFsmError::CallIdMismatch => {
            CoreError::from_code(CoreErrorCode::Conflict)
        }
    }
}

fn response_to_entry(resp: IceServerResponse) -> IceServerEntry {
    IceServerEntry {
        urls: resp.urls,
        username: resp.username,
        credential: resp.credential,
    }
}

fn entry_to_dto(entry: &IceServerEntry) -> IceServerDto {
    IceServerDto {
        urls: entry.urls.clone(),
        username: entry.username.clone(),
        credential: entry.credential.clone(),
    }
}

//! Make-Before-Break P2P->SFU (`UpgradingToSfu`) & `ActiveSfu` handlers for [`super::fsm::CallFsm`].

use crate::sfu::{
    MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS, MAX_SFU_PARTICIPANTS, RECONNECT_MEDIA_DEADLINE_MS,
};

use super::fsm::CallFsm;
use super::types::{CallCommand, CallEffect, CallEndReason, CallFsmError, CallState};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct SfuFsmState {
    pub(super) room_id: Option<String>,
    pub(super) upgrade_started_at_ms: Option<i64>,
    pub(super) reconnect_started_at_ms: Option<i64>,
}

impl SfuFsmState {
    pub(super) const fn new() -> Self {
        Self {
            room_id: None,
            upgrade_started_at_ms: None,
            reconnect_started_at_ms: None,
        }
    }

    pub(super) fn reset(&mut self) {
        self.room_id = None;
        self.upgrade_started_at_ms = None;
        self.reconnect_started_at_ms = None;
    }
}

impl CallFsm {
    pub(super) fn handle_sfu_command(
        &mut self,
        cmd: CallCommand,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        match cmd {
            CallCommand::BeginUpgradeToSfu {
                call_id,
                room_id,
                sfu_signaling_endpoint,
                call_join_token,
                participant_user_ids,
                now_ms,
            } => self.on_begin_upgrade_to_sfu(
                &call_id,
                room_id,
                sfu_signaling_endpoint,
                call_join_token,
                participant_user_ids,
                now_ms,
            ),
            CallCommand::SfuMediaReady {
                call_id,
                room_id,
                now_ms,
            } => self.on_sfu_media_ready(&call_id, &room_id, now_ms),
            CallCommand::FailSfuUpgrade {
                call_id,
                room_id,
                reason,
                ..
            } => self.on_fail_sfu_upgrade(&call_id, &room_id, reason),
            CallCommand::ReconnectMedia {
                call_id,
                room_id,
                jitter_ms,
                reason,
                now_ms,
            } => self.on_reconnect_media(&call_id, &room_id, jitter_ms, reason, now_ms),
            CallCommand::PeerKicked {
                call_id,
                room_id,
                peer_user_id,
                now_ms,
            } => self.on_peer_kicked(&call_id, &room_id, &peer_user_id, now_ms),
            _ => Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "unknown",
            }),
        }
    }

    fn on_begin_upgrade_to_sfu(
        &mut self,
        call_id: &str,
        room_id: String,
        sfu_signaling_endpoint: String,
        call_join_token: String,
        participant_user_ids: Vec<String>,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_state(call_id, CallState::Active, "begin_upgrade_to_sfu")?;
        if room_id.trim().is_empty()
            || sfu_signaling_endpoint.trim().is_empty()
            || call_join_token.trim().is_empty()
        {
            return Err(CallFsmError::InvalidInput(
                "room_id, sfu_signaling_endpoint, and call_join_token are required",
            ));
        }
        if participant_user_ids.len() > MAX_SFU_PARTICIPANTS {
            return Err(CallFsmError::InvalidInput(
                "SFU upgrade participant count exceeds 16",
            ));
        }
        self.state = CallState::UpgradingToSfu;
        self.sfu.room_id = Some(room_id.clone());
        self.sfu.upgrade_started_at_ms = Some(now_ms);
        self.sfu.reconnect_started_at_ms = None;
        Ok(vec![
            CallEffect::StartSfuParallelTransport {
                call_id: call_id.to_owned(),
                room_id,
                sfu_signaling_endpoint,
                call_join_token,
                participant_user_ids,
            },
            CallEffect::StateChanged {
                call_id: call_id.to_owned(),
                from: CallState::Active,
                to: CallState::UpgradingToSfu,
                reason: None,
            },
        ])
    }

    fn on_sfu_media_ready(
        &mut self,
        call_id: &str,
        room_id: &str,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_matching_call(call_id)?;
        self.ensure_matching_sfu_room(room_id)?;
        match self.state {
            CallState::UpgradingToSfu => {
                let elapsed = self
                    .sfu
                    .upgrade_started_at_ms
                    .map_or(0, |s| now_ms.saturating_sub(s).max(0));
                let max_gap = i64::try_from(MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS).unwrap_or(1_500);
                if elapsed > max_gap {
                    return Ok(self.rollback_sfu_to_active(
                        call_id,
                        room_id,
                        "make_before_break_timeout".to_owned(),
                    ));
                }
                self.sfu.upgrade_started_at_ms = None;
                self.state = CallState::ActiveSfu;
                Ok(vec![
                    CallEffect::CloseLegacyP2pConnection {
                        call_id: call_id.to_owned(),
                    },
                    CallEffect::StateChanged {
                        call_id: call_id.to_owned(),
                        from: CallState::UpgradingToSfu,
                        to: CallState::ActiveSfu,
                        reason: None,
                    },
                ])
            }
            CallState::ActiveSfu => {
                let was_reconnecting = self.sfu.reconnect_started_at_ms.take().is_some();
                if was_reconnecting {
                    Ok(vec![CallEffect::SfuMediaReconnected {
                        call_id: call_id.to_owned(),
                        room_id: room_id.to_owned(),
                    }])
                } else {
                    Ok(Vec::new())
                }
            }
            _ => Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "sfu_media_ready",
            }),
        }
    }

    fn on_fail_sfu_upgrade(
        &mut self,
        call_id: &str,
        room_id: &str,
        reason: String,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_state(call_id, CallState::UpgradingToSfu, "fail_sfu_upgrade")?;
        if !room_id.trim().is_empty() {
            self.ensure_matching_sfu_room(room_id)?;
        }
        let target_room = self
            .sfu
            .room_id
            .clone()
            .unwrap_or_else(|| room_id.to_owned());
        Ok(self.rollback_sfu_to_active(call_id, &target_room, reason))
    }

    fn on_reconnect_media(
        &mut self,
        call_id: &str,
        room_id: &str,
        jitter_ms: u32,
        reason: String,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_state(call_id, CallState::ActiveSfu, "reconnect_media")?;
        self.ensure_matching_sfu_room(room_id)?;
        let _ = self.sfu.reconnect_started_at_ms.get_or_insert(now_ms);
        Ok(vec![CallEffect::ReconnectSfuMedia {
            call_id: call_id.to_owned(),
            room_id: room_id.to_owned(),
            jitter_ms,
            reason,
        }])
    }

    fn on_peer_kicked(
        &mut self,
        call_id: &str,
        room_id: &str,
        peer_user_id: &str,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_matching_call(call_id)?;
        if !matches!(self.state, CallState::ActiveSfu | CallState::UpgradingToSfu) {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "peer_kicked",
            });
        }
        self.ensure_matching_sfu_room(room_id)?;
        let is_local = self
            .session
            .as_ref()
            .is_some_and(|s| peer_user_id.trim().is_empty() || s.local_user_id == peer_user_id);
        if is_local {
            return Ok(self.finish_call(call_id, CallEndReason::PeerKicked, now_ms));
        }
        Ok(vec![CallEffect::SfuPeerKicked {
            call_id: call_id.to_owned(),
            room_id: room_id.to_owned(),
            peer_user_id: peer_user_id.to_owned(),
        }])
    }

    pub(super) fn on_tick_upgrading_to_sfu(
        &mut self,
        call_id: &str,
        now_ms: i64,
    ) -> Vec<CallEffect> {
        let max_gap = i64::try_from(MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS).unwrap_or(1_500);
        let timed_out = self
            .sfu
            .upgrade_started_at_ms
            .is_some_and(|s| now_ms.saturating_sub(s) > max_gap);
        if !timed_out {
            return Vec::new();
        }
        let room_id = self.sfu.room_id.clone().unwrap_or_default();
        self.rollback_sfu_to_active(call_id, &room_id, "make_before_break_timeout".to_owned())
    }

    pub(super) fn on_tick_active_sfu(&mut self, call_id: &str, now_ms: i64) -> Vec<CallEffect> {
        let deadline = i64::try_from(RECONNECT_MEDIA_DEADLINE_MS).unwrap_or(5_000);
        let timed_out = self
            .sfu
            .reconnect_started_at_ms
            .is_some_and(|s| now_ms.saturating_sub(s) > deadline);
        if timed_out {
            return self.end_with_hangup(call_id, CallEndReason::NetworkLost, now_ms);
        }
        Vec::new()
    }

    fn rollback_sfu_to_active(
        &mut self,
        call_id: &str,
        room_id: &str,
        reason: String,
    ) -> Vec<CallEffect> {
        self.sfu.reset();
        self.state = CallState::Active;
        vec![
            CallEffect::AbortSfuUpgrade {
                call_id: call_id.to_owned(),
                room_id: room_id.to_owned(),
                reason,
            },
            CallEffect::StateChanged {
                call_id: call_id.to_owned(),
                from: CallState::UpgradingToSfu,
                to: CallState::Active,
                reason: None,
            },
        ]
    }

    fn ensure_matching_sfu_room(&self, room_id: &str) -> Result<(), CallFsmError> {
        if self.sfu.room_id.as_deref() != Some(room_id) {
            return Err(CallFsmError::InvalidInput("SFU room_id mismatch"));
        }
        Ok(())
    }
}

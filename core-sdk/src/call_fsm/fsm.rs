//! Pure deterministic 1-1 P2P Call finite-state machine (`US-017`, `US-018`, `US-020`, `US-021`, `US-022`).

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use uuid::Uuid;

use super::ice_cache::{IceRecoveryTracker, STALE_INCOMING_CALL_MAX_AGE_MS};
use super::media_ops::ResumeActiveCallParams;
use super::sfu_upgrade::SfuFsmState;
use super::transitions::InviteFields;
use super::types::{
    CallCommand, CallEffect, CallEndReason, CallFsmError, CallMediaKind, CallMediaState,
    CallSessionMeta, CallState,
};

/// Default ring timeout (`45_000 ms`, matching server `US-017`).
pub const DEFAULT_RING_TIMEOUT_MS: i64 = STALE_INCOMING_CALL_MAX_AGE_MS;

/// Deterministic glare tie-breaker matching the Server (`UUID(local_user) < UUID(remote_user)`).
#[must_use]
pub fn local_wins_glare(local_user_id: &str, remote_user_id: &str) -> bool {
    match (
        Uuid::parse_str(local_user_id),
        Uuid::parse_str(remote_user_id),
    ) {
        (Ok(local), Ok(remote)) => local < remote,
        _ => local_user_id < remote_user_id,
    }
}

/// Pure, clock-injected 1-1 P2P Call finite-state machine (`Idle -> OutgoingRinging |
/// IncomingRinging -> Connecting -> Active -> Reconnecting -> Ended`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallFsm {
    pub(super) state: CallState,
    pub(super) session: Option<CallSessionMeta>,
    pub(super) media_state: CallMediaState,
    pub(super) ice_recovery: IceRecoveryTracker,
    pub(super) sfu: SfuFsmState,
    pub(super) ring_timeout_ms: i64,
}

impl Default for CallFsm {
    fn default() -> Self {
        Self::new()
    }
}

impl CallFsm {
    /// Creates a new [`CallFsm`] in [`CallState::Idle`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: CallState::Idle,
            session: None,
            media_state: CallMediaState::for_kind(CallMediaKind::Audio),
            ice_recovery: IceRecoveryTracker::new(),
            sfu: SfuFsmState::new(),
            ring_timeout_ms: DEFAULT_RING_TIMEOUT_MS,
        }
    }

    #[must_use]
    pub const fn state(&self) -> CallState {
        self.state
    }

    #[must_use]
    pub const fn session(&self) -> Option<&CallSessionMeta> {
        self.session.as_ref()
    }

    #[must_use]
    pub const fn media_state(&self) -> CallMediaState {
        self.media_state
    }

    #[must_use]
    pub fn sfu_room_id(&self) -> Option<&str> {
        self.sfu.room_id.as_deref()
    }

    #[must_use]
    pub const fn is_sfu_reconnecting(&self) -> bool {
        self.sfu.reconnect_started_at_ms.is_some()
    }

    /// Returns `true` when the FSM has a live non-terminal call (`US-024` background guard).
    #[must_use]
    pub const fn has_active_call(&self) -> bool {
        !matches!(self.state, CallState::Idle | CallState::Ended)
    }

    /// Resets an [`CallState::Ended`] FSM back to [`CallState::Idle`] for the next call.
    pub fn reset(&mut self) {
        self.state = CallState::Idle;
        self.session = None;
        self.media_state = CallMediaState::for_kind(CallMediaKind::Audio);
        self.ice_recovery.reset();
        self.sfu.reset();
    }

    /// Replaces an empty or `"peer"` placeholder `remote_user_id` on an active session once the
    /// real `caller_user_id` arrives via WebSocket `CallInvite` or push (`HRK-G3-P2-03`).
    pub fn update_remote_user_id_if_placeholder(&mut self, call_id: &str, caller_user_id: &str) {
        let trimmed = caller_user_id.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("peer") {
            return;
        }
        if let Some(session) = self.session.as_mut()
            && session.call_id == call_id
            && (session.remote_user_id.trim().is_empty()
                || session.remote_user_id.eq_ignore_ascii_case("peer"))
        {
            trimmed.clone_into(&mut session.remote_user_id);
        }
    }

    /// Applies an Audio-First fallback toggle computed by [`super::bwe_fallback::BweController`]
    /// and returns the outbound `CallMediaStateUpdate` effect when a call is live.
    #[must_use]
    pub fn apply_audio_first_fallback(&mut self, active: bool) -> Vec<CallEffect> {
        let Some(call_id) = self.active_call_id().map(str::to_owned) else {
            return Vec::new();
        };
        self.media_state.audio_first_fallback_active = active;
        self.media_state.camera_enabled = !active && !self.media_state.user_camera_muted;
        self.emit_media_state_effects(&call_id)
    }

    /// Processes a [`CallCommand`] and returns deterministic [`CallEffect`] values.
    pub fn handle(&mut self, cmd: CallCommand) -> Result<Vec<CallEffect>, CallFsmError> {
        match cmd {
            CallCommand::StartOutgoing {
                call_id,
                conversation_id,
                local_user_id,
                local_device_id,
                remote_user_id,
                media_kind,
                sdp_offer,
                now_ms,
            } => self.on_start_outgoing(
                InviteFields::new(
                    call_id,
                    conversation_id,
                    local_user_id,
                    local_device_id,
                    remote_user_id,
                    media_kind,
                    sdp_offer,
                ),
                now_ms,
            ),
            CallCommand::ReceiveIncomingInvite {
                call_id,
                conversation_id,
                local_user_id,
                local_device_id,
                caller_user_id,
                media_kind,
                sdp_offer,
                created_at_ms,
                now_ms,
            } => self.on_receive_incoming(
                InviteFields::new(
                    call_id,
                    conversation_id,
                    local_user_id,
                    local_device_id,
                    caller_user_id,
                    media_kind,
                    sdp_offer,
                ),
                created_at_ms,
                now_ms,
            ),
            CallCommand::AcceptIncoming {
                call_id,
                sdp_answer,
                now_ms,
            } => self.on_accept_incoming(&call_id, sdp_answer, now_ms),
            CallCommand::ReceiveAnswer {
                call_id,
                sdp_answer,
                ..
            } => self.on_receive_answer(&call_id, sdp_answer),
            CallCommand::Tick { now_ms } => Ok(self.on_tick(now_ms)),
            other => self.handle_lifecycle_and_media(other),
        }
    }

    fn handle_lifecycle_and_media(
        &mut self,
        cmd: CallCommand,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        match cmd {
            CallCommand::MediaConnected { call_id, now_ms } => {
                self.on_media_connected(&call_id, now_ms)
            }
            CallCommand::MediaDisconnected { call_id, now_ms } => {
                self.on_media_disconnected(&call_id, now_ms)
            }
            CallCommand::NetworkChanged {
                call_id,
                route,
                sdp_offer,
                now_ms,
            } => self.on_network_changed(&call_id, route, sdp_offer, now_ms),
            CallCommand::ReceiveRinging { call_id, .. } => {
                self.ensure_state(&call_id, CallState::OutgoingRinging, "receive_ringing")?;
                Ok(Vec::new())
            }
            CallCommand::RejectIncoming {
                call_id,
                reason,
                now_ms,
            } => self.on_reject_incoming(&call_id, reason, now_ms),
            CallCommand::CancelOutgoing {
                call_id,
                reason,
                now_ms,
            } => self.on_cancel_outgoing(&call_id, reason, now_ms),
            CallCommand::Hangup {
                call_id,
                reason,
                now_ms,
            } => {
                self.ensure_live(&call_id, "hangup")?;
                Ok(self.end_with_hangup(&call_id, reason, now_ms))
            }
            other => self.handle_recovery_and_remote(other),
        }
    }

    fn handle_recovery_and_remote(
        &mut self,
        cmd: CallCommand,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        match cmd {
            CallCommand::ResumeActiveCall {
                call_id,
                conversation_id,
                local_user_id,
                local_device_id,
                remote_user_id,
                media_kind,
                is_caller,
                started_at_ms,
                answered_at_ms,
                now_ms,
            } => self.on_resume_active_call(ResumeActiveCallParams {
                call_id,
                conversation_id,
                local_user_id,
                local_device_id,
                remote_user_id,
                media_kind,
                is_caller,
                started_at_ms,
                answered_at_ms,
                now_ms,
            }),
            CallCommand::PeerReconnecting { call_id, now_ms } => {
                self.on_peer_reconnecting(&call_id, now_ms)
            }
            other => self.handle_remote_and_ice(other),
        }
    }

    fn handle_remote_and_ice(&mut self, cmd: CallCommand) -> Result<Vec<CallEffect>, CallFsmError> {
        match cmd {
            CallCommand::ReceiveReject {
                call_id,
                reason,
                now_ms,
            }
            | CallCommand::ReceiveCancel {
                call_id,
                reason,
                now_ms,
            }
            | CallCommand::ReceiveHangup {
                call_id,
                reason,
                now_ms,
            } => self.on_remote_end(&call_id, reason, now_ms),
            CallCommand::ReceiveBusy { call_id, now_ms } => {
                self.on_remote_end(&call_id, CallEndReason::Busy, now_ms)
            }
            CallCommand::ReceiveTimeout { call_id, now_ms } => {
                self.on_remote_end(&call_id, CallEndReason::Timeout, now_ms)
            }
            CallCommand::ReceiveAnsweredElsewhere {
                call_id,
                winning_device_id,
                now_ms,
            } => self.on_receive_answered_elsewhere(&call_id, &winning_device_id, now_ms),
            CallCommand::ReceiveIceRestart {
                call_id,
                sdp,
                is_answer,
                now_ms,
            } => self.on_receive_ice_restart(&call_id, sdp, is_answer, now_ms),
            CallCommand::SendIceCandidate {
                call_id,
                candidate,
                sdp_mid,
                sdp_mline_index,
            } => self.on_send_ice_candidate(&call_id, candidate, sdp_mid, sdp_mline_index),
            CallCommand::ReceiveIceCandidate {
                call_id,
                candidate,
                sdp_mid,
                sdp_mline_index,
            } => self.on_receive_ice_candidate(&call_id, candidate, sdp_mid, sdp_mline_index),
            CallCommand::UpdateLocalMediaState {
                call_id,
                mic_muted,
                camera_enabled,
                screen_share_active,
            } => {
                self.on_update_media_state(&call_id, mic_muted, camera_enabled, screen_share_active)
            }
            other => self.handle_sfu_command(other),
        }
    }

    pub(super) fn active_call_id(&self) -> Option<&str> {
        self.has_active_call()
            .then(|| self.session.as_ref().map(|s| s.call_id.as_str()))
            .flatten()
    }

    pub(super) fn ensure_matching_call(&self, call_id: &str) -> Result<(), CallFsmError> {
        match self.session.as_ref() {
            Some(session) if session.call_id == call_id => Ok(()),
            _ => Err(CallFsmError::CallIdMismatch),
        }
    }

    pub(super) fn ensure_state(
        &self,
        call_id: &str,
        expected: CallState,
        action: &'static str,
    ) -> Result<(), CallFsmError> {
        self.ensure_matching_call(call_id)?;
        if self.state != expected {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action,
            });
        }
        Ok(())
    }

    pub(super) fn ensure_live(
        &self,
        call_id: &str,
        action: &'static str,
    ) -> Result<(), CallFsmError> {
        self.ensure_matching_call(call_id)?;
        if !self.has_active_call() {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action,
            });
        }
        Ok(())
    }

    pub(super) fn emit_media_state_effects(&self, call_id: &str) -> Vec<CallEffect> {
        vec![
            wrap_signal(wire_payload::Body::CallMediaStateUpdate(
                proto::CallMediaStateUpdate {
                    call_id: call_id.to_owned(),
                    mic_muted: self.media_state.mic_muted,
                    camera_enabled: self.media_state.camera_enabled,
                    screen_share_active: self.media_state.screen_share_active,
                    audio_first_fallback_active: self.media_state.audio_first_fallback_active,
                },
            )),
            CallEffect::ApplyMediaState {
                call_id: call_id.to_owned(),
                state: self.media_state,
            },
        ]
    }
}

pub(super) fn wrap_signal(body: wire_payload::Body) -> CallEffect {
    CallEffect::SendSignal(Box::new(proto::WirePayload { body: Some(body) }))
}

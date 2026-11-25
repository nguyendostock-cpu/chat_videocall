//! ICE candidate, media state, termination, and timer tick handlers for [`super::fsm::CallFsm`].

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use super::fsm::{CallFsm, wrap_signal};
use super::types::{
    CallEffect, CallEndReason, CallFsmError, CallMediaKind, CallMediaState, CallSessionMeta,
    CallState,
};

pub(super) struct ResumeActiveCallParams {
    pub(super) call_id: String,
    pub(super) conversation_id: String,
    pub(super) local_user_id: String,
    pub(super) local_device_id: String,
    pub(super) remote_user_id: String,
    pub(super) media_kind: CallMediaKind,
    pub(super) is_caller: bool,
    pub(super) started_at_ms: i64,
    pub(super) answered_at_ms: i64,
    pub(super) now_ms: i64,
}

impl CallFsm {
    pub(super) fn on_reject_incoming(
        &mut self,
        call_id: &str,
        reason: CallEndReason,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_state(call_id, CallState::IncomingRinging, "reject_incoming")?;
        let sig = wrap_signal(wire_payload::Body::CallReject(proto::CallReject {
            call_id: call_id.to_owned(),
            reason: reason.as_wire_str().to_owned(),
        }));
        Ok(self.finish_with_signal(call_id, reason, now_ms, sig))
    }

    pub(super) fn on_cancel_outgoing(
        &mut self,
        call_id: &str,
        reason: CallEndReason,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_state(call_id, CallState::OutgoingRinging, "cancel_outgoing")?;
        let sig = wrap_signal(wire_payload::Body::CallCancel(proto::CallCancel {
            call_id: call_id.to_owned(),
            reason: reason.as_wire_str().to_owned(),
        }));
        Ok(self.finish_with_signal(call_id, reason, now_ms, sig))
    }

    pub(super) fn on_resume_active_call(
        &mut self,
        p: ResumeActiveCallParams,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        if !matches!(self.state, CallState::Idle | CallState::Ended) {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "resume_active_call",
            });
        }
        if p.call_id.trim().is_empty() || p.conversation_id.trim().is_empty() {
            return Err(CallFsmError::InvalidInput(
                "call_id and conversation_id are required",
            ));
        }
        let from = self.state;
        let call_id = p.call_id.clone();
        self.ice_recovery.reset();
        self.sfu.reset();
        self.media_state = CallMediaState::for_kind(p.media_kind);
        self.session = Some(CallSessionMeta {
            call_id: p.call_id,
            conversation_id: p.conversation_id,
            local_user_id: p.local_user_id,
            local_device_id: p.local_device_id,
            remote_user_id: p.remote_user_id,
            media_kind: p.media_kind,
            is_caller: p.is_caller,
            started_at_ms: p.started_at_ms,
            connected_at_ms: Some(p.answered_at_ms),
            ended_at_ms: None,
            end_reason: None,
        });
        self.ice_recovery.on_media_disconnected(p.now_ms);
        self.state = CallState::Reconnecting;
        Ok(vec![CallEffect::StateChanged {
            call_id,
            from,
            to: CallState::Reconnecting,
            reason: None,
        }])
    }

    pub(super) fn on_receive_ice_restart(
        &mut self,
        call_id: &str,
        sdp: String,
        is_answer: bool,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_matching_call(call_id)?;
        if !matches!(
            self.state,
            CallState::Connecting | CallState::Active | CallState::Reconnecting
        ) {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "receive_ice_restart",
            });
        }
        if sdp.trim().is_empty() {
            return Err(CallFsmError::InvalidInput("ice restart sdp is required"));
        }
        let mut effects = vec![CallEffect::ApplyRemoteSdp {
            call_id: call_id.to_owned(),
            sdp,
            is_offer: !is_answer,
        }];
        if is_answer && self.state == CallState::Reconnecting {
            let from = self.state;
            self.state = CallState::Active;
            self.ice_recovery.on_media_connected();
            if let Some(session) = self.session.as_mut()
                && session.connected_at_ms.is_none()
            {
                session.connected_at_ms = Some(now_ms);
            }
            effects.push(CallEffect::StateChanged {
                call_id: call_id.to_owned(),
                from,
                to: CallState::Active,
                reason: None,
            });
        }
        Ok(effects)
    }

    pub(super) fn on_send_ice_candidate(
        &self,
        call_id: &str,
        candidate: String,
        sdp_mid: String,
        sdp_mline_index: u32,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_live(call_id, "send_ice_candidate")?;
        if candidate.trim().is_empty() {
            return Err(CallFsmError::InvalidInput("candidate is required"));
        }
        Ok(vec![wrap_signal(wire_payload::Body::CallIceCandidate(
            proto::CallIceCandidate {
                call_id: call_id.to_owned(),
                candidate,
                sdp_mid,
                sdp_mline_index,
            },
        ))])
    }

    pub(super) fn on_receive_ice_candidate(
        &self,
        call_id: &str,
        candidate: String,
        sdp_mid: String,
        sdp_mline_index: u32,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_live(call_id, "receive_ice_candidate")?;
        Ok(vec![CallEffect::AddRemoteIceCandidate {
            call_id: call_id.to_owned(),
            candidate,
            sdp_mid,
            sdp_mline_index,
        }])
    }

    pub(super) fn on_update_media_state(
        &mut self,
        call_id: &str,
        mic_muted: bool,
        camera_enabled: bool,
        screen_share_active: bool,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_live(call_id, "update_media_state")?;
        self.media_state.mic_muted = mic_muted;
        self.media_state.user_camera_muted = !camera_enabled;
        self.media_state.camera_enabled =
            camera_enabled && !self.media_state.audio_first_fallback_active;
        self.media_state.screen_share_active = screen_share_active;
        Ok(self.emit_media_state_effects(call_id))
    }

    pub(super) fn on_receive_answered_elsewhere(
        &mut self,
        call_id: &str,
        winning_device_id: &str,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_matching_call(call_id)?;
        if !winning_device_id.is_empty()
            && self.session.as_ref().is_some_and(|s| {
                !s.local_device_id.is_empty() && s.local_device_id == winning_device_id
            })
        {
            return Ok(Vec::new());
        }
        self.on_remote_end(call_id, CallEndReason::AnsweredElsewhere, now_ms)
    }

    pub(super) fn on_remote_end(
        &mut self,
        call_id: &str,
        reason: CallEndReason,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_matching_call(call_id)?;
        if !self.has_active_call() {
            return Ok(Vec::new());
        }
        Ok(self.finish_call(call_id, reason, now_ms))
    }

    pub(super) fn on_tick(&mut self, now_ms: i64) -> Vec<CallEffect> {
        let Some(call_id) = self.active_call_id().map(str::to_owned) else {
            return Vec::new();
        };
        match self.state {
            CallState::OutgoingRinging | CallState::IncomingRinging => {
                let started = self.session.as_ref().map_or(now_ms, |s| s.started_at_ms);
                if now_ms.saturating_sub(started) >= self.ring_timeout_ms {
                    return self.finish_call(&call_id, CallEndReason::Timeout, now_ms);
                }
                Vec::new()
            }
            CallState::Connecting if self.ice_recovery.is_callkit_accept_timed_out(now_ms) => {
                self.end_with_hangup(&call_id, CallEndReason::CallKitAcceptTimeout, now_ms)
            }
            CallState::Reconnecting if self.ice_recovery.is_network_lost(now_ms) => {
                self.end_with_hangup(&call_id, CallEndReason::NetworkLost, now_ms)
            }
            CallState::UpgradingToSfu => self.on_tick_upgrading_to_sfu(&call_id, now_ms),
            CallState::ActiveSfu => self.on_tick_active_sfu(&call_id, now_ms),
            _ => Vec::new(),
        }
    }

    pub(super) fn end_with_hangup(
        &mut self,
        call_id: &str,
        reason: CallEndReason,
        now_ms: i64,
    ) -> Vec<CallEffect> {
        let sig = wrap_signal(wire_payload::Body::CallHangup(proto::CallHangup {
            call_id: call_id.to_owned(),
            reason: reason.as_wire_str().to_owned(),
        }));
        self.finish_with_signal(call_id, reason, now_ms, sig)
    }

    fn finish_with_signal(
        &mut self,
        call_id: &str,
        reason: CallEndReason,
        now_ms: i64,
        signal: CallEffect,
    ) -> Vec<CallEffect> {
        let mut effects = vec![signal];
        effects.extend(self.finish_call(call_id, reason, now_ms));
        effects
    }

    pub(super) fn finish_call(
        &mut self,
        call_id: &str,
        reason: CallEndReason,
        now_ms: i64,
    ) -> Vec<CallEffect> {
        let from = self.state;
        self.state = CallState::Ended;
        self.ice_recovery.reset();
        let active_sfu_room = self.sfu.room_id.take();
        self.sfu.reset();
        if let Some(session) = self.session.as_mut() {
            session.ended_at_ms = Some(now_ms);
            session.end_reason = Some(reason);
        }
        let mut effects = Vec::new();
        if matches!(from, CallState::UpgradingToSfu | CallState::ActiveSfu)
            && let Some(room_id) = active_sfu_room
        {
            effects.push(CallEffect::CloseSfuTransport {
                call_id: call_id.to_owned(),
                room_id,
            });
        }
        effects.push(CallEffect::StateChanged {
            call_id: call_id.to_owned(),
            from,
            to: CallState::Ended,
            reason: Some(reason),
        });
        effects.push(CallEffect::CleanupCallKit {
            call_id: call_id.to_owned(),
            reason,
        });
        effects
    }
}

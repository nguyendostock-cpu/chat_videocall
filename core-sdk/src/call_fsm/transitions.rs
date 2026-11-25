//! Invite, glare resolution, answer, and connectivity state transitions for [`super::fsm::CallFsm`].

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use super::fsm::{CallFsm, local_wins_glare, wrap_signal};
use super::ice_cache::{NetworkRouteKind, build_ice_restart_frame, is_stale_incoming_call};
use super::types::{
    CallEffect, CallFsmError, CallMediaKind, CallMediaState, CallSessionMeta, CallState,
};

pub(super) struct InviteFields {
    pub(super) call_id: String,
    pub(super) conversation_id: String,
    pub(super) local_user_id: String,
    pub(super) local_device_id: String,
    pub(super) remote_user_id: String,
    pub(super) media_kind: CallMediaKind,
    pub(super) sdp_offer: String,
}

impl InviteFields {
    pub(super) const fn new(
        call_id: String,
        conversation_id: String,
        local_user_id: String,
        local_device_id: String,
        remote_user_id: String,
        media_kind: CallMediaKind,
        sdp_offer: String,
    ) -> Self {
        Self {
            call_id,
            conversation_id,
            local_user_id,
            local_device_id,
            remote_user_id,
            media_kind,
            sdp_offer,
        }
    }
}

impl CallFsm {
    pub(super) fn on_start_outgoing(
        &mut self,
        p: InviteFields,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        if !matches!(self.state, CallState::Idle | CallState::Ended) {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "start_outgoing",
            });
        }
        if p.call_id.trim().is_empty()
            || p.conversation_id.trim().is_empty()
            || p.sdp_offer.trim().is_empty()
        {
            return Err(CallFsmError::InvalidInput(
                "call_id, conversation_id, and sdp_offer are required",
            ));
        }

        let from = self.state;
        let call_id = p.call_id.clone();
        let invite = proto::CallInvite {
            call_id: p.call_id.clone(),
            conversation_id: p.conversation_id.clone(),
            caller_user_id: p.local_user_id.clone(),
            caller_device_id: p.local_device_id.clone(),
            media_kind: p.media_kind.to_proto() as i32,
            sdp_offer: p.sdp_offer.clone(),
            created_at_ms: now_ms,
        };
        self.init_session(p, true, now_ms, CallState::OutgoingRinging);
        Ok(vec![
            wrap_signal(wire_payload::Body::CallInvite(invite)),
            CallEffect::StateChanged {
                call_id,
                from,
                to: CallState::OutgoingRinging,
                reason: None,
            },
        ])
    }

    pub(super) fn on_receive_incoming(
        &mut self,
        p: InviteFields,
        created_at_ms: i64,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        if p.call_id.trim().is_empty() || p.sdp_offer.trim().is_empty() {
            return Err(CallFsmError::InvalidInput(
                "call_id and sdp_offer are required",
            ));
        }
        if is_stale_incoming_call(created_at_ms, now_ms) {
            return Ok(vec![CallEffect::StaleIncomingDropped {
                call_id: p.call_id,
                age_ms: now_ms.saturating_sub(created_at_ms),
            }]);
        }
        if self.state == CallState::OutgoingRinging {
            return self.resolve_incoming_glare(p, now_ms);
        }
        if !matches!(self.state, CallState::Idle | CallState::Ended) {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "receive_incoming_invite",
            });
        }
        Ok(self.enter_incoming_ringing(p, now_ms))
    }

    fn resolve_incoming_glare(
        &mut self,
        p: InviteFields,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        let Some(existing) = self.session.as_ref() else {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "glare_without_session",
            });
        };
        if existing.conversation_id != p.conversation_id {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "receive_incoming_while_busy",
            });
        }
        if local_wins_glare(&existing.local_user_id, &p.remote_user_id) {
            return Ok(vec![CallEffect::GlareResolved {
                winning_call_id: existing.call_id.clone(),
                local_wins: true,
            }]);
        }
        let mut effects = vec![CallEffect::GlareResolved {
            winning_call_id: p.call_id.clone(),
            local_wins: false,
        }];
        effects.extend(self.enter_incoming_ringing(p, now_ms));
        Ok(effects)
    }

    fn enter_incoming_ringing(&mut self, p: InviteFields, now_ms: i64) -> Vec<CallEffect> {
        let from = self.state;
        let call_id = p.call_id.clone();
        let sdp_offer = p.sdp_offer.clone();
        self.init_session(p, false, now_ms, CallState::IncomingRinging);
        vec![
            CallEffect::StateChanged {
                call_id: call_id.clone(),
                from,
                to: CallState::IncomingRinging,
                reason: None,
            },
            CallEffect::ApplyRemoteSdp {
                call_id,
                sdp: sdp_offer,
                is_offer: true,
            },
        ]
    }

    fn init_session(&mut self, p: InviteFields, is_caller: bool, now_ms: i64, next: CallState) {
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
            is_caller,
            started_at_ms: now_ms,
            connected_at_ms: None,
            ended_at_ms: None,
            end_reason: None,
        });
        self.state = next;
    }

    pub(super) fn on_accept_incoming(
        &mut self,
        call_id: &str,
        sdp_answer: String,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_state(call_id, CallState::IncomingRinging, "accept_incoming")?;
        if sdp_answer.trim().is_empty() {
            return Err(CallFsmError::InvalidInput("sdp_answer is required"));
        }
        let device_id = self
            .session
            .as_ref()
            .map(|s| s.local_device_id.clone())
            .unwrap_or_default();
        self.ice_recovery.on_callkit_accepted(now_ms);
        let from = self.state;
        self.state = CallState::Connecting;
        Ok(vec![
            wrap_signal(wire_payload::Body::CallAnswer(proto::CallAnswer {
                call_id: call_id.to_owned(),
                callee_device_id: device_id,
                sdp_answer,
            })),
            CallEffect::StateChanged {
                call_id: call_id.to_owned(),
                from,
                to: CallState::Connecting,
                reason: None,
            },
        ])
    }

    pub(super) fn on_receive_answer(
        &mut self,
        call_id: &str,
        sdp_answer: String,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_state(call_id, CallState::OutgoingRinging, "receive_answer")?;
        if sdp_answer.trim().is_empty() {
            return Err(CallFsmError::InvalidInput("sdp_answer is required"));
        }
        let from = self.state;
        self.state = CallState::Connecting;
        Ok(vec![
            CallEffect::ApplyRemoteSdp {
                call_id: call_id.to_owned(),
                sdp: sdp_answer,
                is_offer: false,
            },
            CallEffect::StateChanged {
                call_id: call_id.to_owned(),
                from,
                to: CallState::Connecting,
                reason: None,
            },
        ])
    }

    pub(super) fn on_media_connected(
        &mut self,
        call_id: &str,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_matching_call(call_id)?;
        if !matches!(self.state, CallState::Connecting | CallState::Reconnecting) {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "media_connected",
            });
        }
        let from = self.state;
        self.state = CallState::Active;
        self.ice_recovery.on_media_connected();
        if let Some(session) = self.session.as_mut()
            && session.connected_at_ms.is_none()
        {
            session.connected_at_ms = Some(now_ms);
        }
        Ok(vec![CallEffect::StateChanged {
            call_id: call_id.to_owned(),
            from,
            to: CallState::Active,
            reason: None,
        }])
    }

    pub(super) fn on_media_disconnected(
        &mut self,
        call_id: &str,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_matching_call(call_id)?;
        if !matches!(self.state, CallState::Active | CallState::Reconnecting) {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "media_disconnected",
            });
        }
        self.ice_recovery.on_media_disconnected(now_ms);
        let from = self.state;
        self.state = CallState::Reconnecting;
        if from == CallState::Reconnecting {
            return Ok(Vec::new());
        }
        Ok(vec![CallEffect::StateChanged {
            call_id: call_id.to_owned(),
            from,
            to: CallState::Reconnecting,
            reason: None,
        }])
    }

    pub(super) fn on_peer_reconnecting(
        &mut self,
        call_id: &str,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_matching_call(call_id)?;
        if !matches!(
            self.state,
            CallState::Connecting | CallState::Active | CallState::Reconnecting
        ) {
            return Err(CallFsmError::InvalidTransition {
                from: self.state,
                action: "peer_reconnecting",
            });
        }
        self.ice_recovery.on_media_disconnected(now_ms);
        let from = self.state;
        self.state = CallState::Reconnecting;
        if from == CallState::Reconnecting {
            return Ok(Vec::new());
        }
        Ok(vec![CallEffect::StateChanged {
            call_id: call_id.to_owned(),
            from,
            to: CallState::Reconnecting,
            reason: None,
        }])
    }

    pub(super) fn on_network_changed(
        &mut self,
        call_id: &str,
        route: NetworkRouteKind,
        sdp_offer: Option<String>,
        now_ms: i64,
    ) -> Result<Vec<CallEffect>, CallFsmError> {
        self.ensure_matching_call(call_id)?;
        let switched = self.ice_recovery.on_network_route_changed(route, now_ms);
        if !switched || !matches!(self.state, CallState::Active | CallState::Reconnecting) {
            return Ok(Vec::new());
        }
        let mut effects = Vec::new();
        let from = self.state;
        self.state = CallState::Reconnecting;
        if from != CallState::Reconnecting {
            effects.push(CallEffect::StateChanged {
                call_id: call_id.to_owned(),
                from,
                to: CallState::Reconnecting,
                reason: None,
            });
        }
        match sdp_offer.filter(|s| !s.trim().is_empty()) {
            Some(offer) => effects.push(CallEffect::SendSignal(Box::new(build_ice_restart_frame(
                call_id, offer, false,
            )))),
            None => effects.push(CallEffect::TriggerIceRestart {
                call_id: call_id.to_owned(),
            }),
        }
        Ok(effects)
    }
}

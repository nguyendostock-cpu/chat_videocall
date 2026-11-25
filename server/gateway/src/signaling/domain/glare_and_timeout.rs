//! Glare resolution, offline-wake ringing invite replay, and `45s` timeout collection.
//!
//! Functional Core: 0% SQL, 0% HTTP, 0% Tokio, 0% wall-clock I/O.

use uuid::Uuid;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::push::CallPushMediaKind;

use super::super::outcomes::{InviteDecision, TimeoutOutcome};
use super::super::types::{
    CallEndOutcome, CallEventRecord, CallPhase, CallSession, GLARE_WINDOW_MS,
    ParticipantDisconnectState, ValidatedCallInvite,
};
use super::{CallRegistry, resolve_glare_winner};

impl CallRegistry {
    /// Reconstructs a `CallInvite` wire frame when `callee_user_id` currently has an unexpired
    /// `Ringing` call awaiting answer (used when a background-woken device reconnects `/v1/ws`).
    #[must_use]
    pub fn ringing_invite_for_callee(
        &self,
        callee_user_id: Uuid,
        now_ms: i64,
        ring_timeout_ms: i64,
    ) -> Option<proto::WirePayload> {
        let call_id = self.by_user.get(&callee_user_id)?;
        let session = self.by_call_id.get(call_id)?;
        if session.callee_user_id != callee_user_id || session.phase != CallPhase::Ringing {
            return None;
        }
        let cutoff = ring_timeout_ms.max(1);
        if now_ms.saturating_sub(session.created_at_ms) >= cutoff {
            return None;
        }
        let sdp_offer = session.pending_sdp_offer.as_ref()?;
        let proto_kind = match session.media_kind {
            CallPushMediaKind::Audio => proto::CallMediaKind::Audio,
            CallPushMediaKind::Video => proto::CallMediaKind::Video,
        };
        Some(proto::WirePayload {
            body: Some(wire_payload::Body::CallInvite(proto::CallInvite {
                call_id: session.call_id.clone(),
                conversation_id: session.conversation_id.to_string(),
                caller_user_id: session.caller_user_id.to_string(),
                caller_device_id: session.caller_device_id.to_string(),
                media_kind: proto_kind as i32,
                sdp_offer: sdp_offer.expose().clone(),
                created_at_ms: session.created_at_ms,
            })),
        })
    }

    /// Sweeps all `Ringing` calls whose age reached `timeout_ms` (default `45_000 ms`).
    pub fn collect_expired_ringing(&mut self, now_ms: i64, timeout_ms: i64) -> Vec<TimeoutOutcome> {
        let cutoff = timeout_ms.max(1);
        let expired_ids: Vec<String> = self
            .by_call_id
            .values()
            .filter(|call| {
                call.phase == CallPhase::Ringing
                    && now_ms.saturating_sub(call.created_at_ms) >= cutoff
            })
            .map(|call| call.call_id.clone())
            .collect();

        expired_ids
            .into_iter()
            .filter_map(|id| self.remove_session(&id))
            .map(|removed| TimeoutOutcome {
                call_id: removed.call_id.clone(),
                conversation_id: removed.conversation_id,
                caller_user_id: removed.caller_user_id,
                callee_user_id: removed.callee_user_id,
                record: CallEventRecord {
                    conversation_id: removed.conversation_id,
                    actor_user_id: removed.caller_user_id,
                    call_id: removed.call_id,
                    media_kind: removed.media_kind,
                    outcome: CallEndOutcome::Missed,
                    duration_secs: 0,
                    started_at_ms: removed.created_at_ms,
                    ended_at_ms: now_ms,
                },
            })
            .collect()
    }

    pub(super) fn check_conflict_or_glare(
        &mut self,
        invite: &ValidatedCallInvite,
        initiator_id: Uuid,
        initiator_device_id: Uuid,
        peer_id: Uuid,
        now_ms: i64,
    ) -> Option<InviteDecision> {
        let existing_id = self.by_user.get(&initiator_id)?.clone();
        let existing = self.by_call_id.get(&existing_id)?;
        let is_glare = existing.phase == CallPhase::Ringing
            && existing.conversation_id == invite.conversation_id
            && existing.caller_user_id == peer_id
            && existing.callee_user_id == initiator_id
            && now_ms.saturating_sub(existing.created_at_ms) < GLARE_WINDOW_MS;
        if !is_glare {
            return Some(InviteDecision::Busy {
                call_id: invite.call_id.clone(),
            });
        }
        if resolve_glare_winner(existing.caller_user_id, initiator_id) == existing.caller_user_id {
            return Some(InviteDecision::GlareIncomingLost {
                winning_call_id: existing_id,
                losing_call_id: invite.call_id.clone(),
            });
        }
        let replaced_call = self.remove_session(&existing_id)?;
        let new_call =
            build_ringing_session(invite, initiator_id, initiator_device_id, peer_id, now_ms);
        self.insert_session(new_call.clone());
        Some(InviteDecision::GlareExistingReplaced {
            replaced_call: Box::new(replaced_call),
            new_call: Box::new(new_call),
        })
    }
}

pub(super) fn build_ringing_session(
    invite: &ValidatedCallInvite,
    initiator_id: Uuid,
    initiator_device_id: Uuid,
    peer_id: Uuid,
    now_ms: i64,
) -> CallSession {
    CallSession {
        call_id: invite.call_id.clone(),
        conversation_id: invite.conversation_id,
        caller_user_id: initiator_id,
        caller_device_id: initiator_device_id,
        callee_user_id: peer_id,
        callee_winning_device_id: None,
        media_kind: invite.media_kind,
        phase: CallPhase::Ringing,
        created_at_ms: now_ms,
        answered_at_ms: None,
        pending_sdp_offer: Some(invite.sdp_offer.clone()),
        activity_seq: 0,
        caller_disconnect: ParticipantDisconnectState::default(),
        callee_disconnect: ParticipantDisconnectState::default(),
    }
}

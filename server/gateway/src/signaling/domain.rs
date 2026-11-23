//! Pure 1-1 call signaling state machine: deterministic glare resolver (`Uuid(a) < Uuid(b)`),
//! busy guard, multi-device ring suppression, and `45s` timeout sweeper (`WP-15`, `US-017`).
//!
//! Functional Core: 0% SQL, 0% HTTP, 0% Tokio, 0% wall-clock I/O.

use std::collections::HashMap;

use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::push::CallPushMediaKind;

use super::outcomes::{
    AnswerOutcome, InviteDecision, RelayTarget, TerminateOutcome, TimeoutOutcome,
    build_terminate_outcome,
};
use super::types::{
    CallEndOutcome, CallEventRecord, CallPhase, CallSession, GLARE_WINDOW_MS, MAX_ACTIVE_CALLS,
    ValidatedCallInvite,
};

/// Deterministic glare tie-breaker (`US-017` AC#2): smaller `Uuid` always wins.
#[must_use]
pub fn resolve_glare_winner(user_a: Uuid, user_b: Uuid) -> Uuid {
    user_a.min(user_b)
}

/// Bounded in-memory registry of active and ringing 1-1 calls.
#[derive(Debug, Default)]
pub struct CallRegistry {
    by_call_id: HashMap<String, CallSession>,
    by_user: HashMap<Uuid, String>,
}

impl CallRegistry {
    /// Number of currently active or ringing 1-1 calls.
    #[must_use]
    pub fn active_call_count(&self) -> usize {
        self.by_call_id.len()
    }

    /// Returns `true` when `user_id` currently owns or participates in a call.
    #[must_use]
    pub fn is_user_in_call(&self, user_id: Uuid) -> bool {
        self.by_user.contains_key(&user_id)
    }

    /// Looks up a session snapshot by `call_id`.
    #[must_use]
    pub fn get_call(&self, call_id: &str) -> Option<&CallSession> {
        self.by_call_id.get(call_id)
    }

    /// Evaluates a validated `CallInvite`, handling deterministic glare (`< 500 ms`) and `CallBusy`.
    pub fn evaluate_invite(
        &mut self,
        invite: &ValidatedCallInvite,
        initiator_id: Uuid,
        initiator_device_id: Uuid,
        peer_id: Uuid,
        now_ms: i64,
    ) -> Result<InviteDecision, AppError> {
        if initiator_id == peer_id {
            return Err(AppError::InvalidInput {
                message: "cannot initiate a 1-1 call with yourself".to_owned(),
            });
        }
        if self.by_call_id.contains_key(&invite.call_id) {
            return Err(AppError::Conflict {
                message: "call_id already active".to_owned(),
            });
        }
        if let Some(decision) =
            self.check_conflict_or_glare(invite, initiator_id, initiator_device_id, peer_id, now_ms)
        {
            return Ok(decision);
        }
        if self.by_user.contains_key(&peer_id) {
            return Ok(InviteDecision::Busy {
                call_id: invite.call_id.clone(),
            });
        }
        if self.by_call_id.len() >= MAX_ACTIVE_CALLS {
            return Err(AppError::RoomCapacityReached);
        }

        let session =
            build_ringing_session(invite, initiator_id, initiator_device_id, peer_id, now_ms);
        self.insert_session(session.clone());
        Ok(InviteDecision::Accepted(session))
    }

    /// Validates `CallRinging` from the callee and returns the caller relay target.
    pub fn apply_ringing(
        &self,
        call_id: &str,
        actor_user_id: Uuid,
    ) -> Result<RelayTarget, AppError> {
        let session = self.require_session(call_id)?;
        if session.callee_user_id != actor_user_id {
            return Err(AppError::Forbidden);
        }
        if session.phase != CallPhase::Ringing {
            return Err(AppError::Conflict {
                message: "call is no longer ringing".to_owned(),
            });
        }
        Ok(RelayTarget {
            user_id: session.caller_user_id,
            device_id: Some(session.caller_device_id),
        })
    }

    /// Transitions a ringing call to `Active` on `actor_device_id` (`CallAnsweredElsewhere`).
    pub fn apply_answer(
        &mut self,
        call_id: &str,
        actor_user_id: Uuid,
        actor_device_id: Uuid,
        now_ms: i64,
    ) -> Result<AnswerOutcome, AppError> {
        let session = self.by_call_id.get_mut(call_id).ok_or(AppError::NotFound)?;
        if session.callee_user_id != actor_user_id {
            return Err(AppError::Forbidden);
        }
        if session.phase != CallPhase::Ringing {
            return Err(AppError::Conflict {
                message: "call has already been answered".to_owned(),
            });
        }
        session.phase = CallPhase::Active;
        session.answered_at_ms = Some(now_ms);
        session.callee_winning_device_id = Some(actor_device_id);
        session.pending_sdp_offer = None;
        Ok(AnswerOutcome {
            call_id: session.call_id.clone(),
            conversation_id: session.conversation_id,
            caller_user_id: session.caller_user_id,
            caller_device_id: session.caller_device_id,
            callee_user_id: session.callee_user_id,
            winning_device_id: actor_device_id,
        })
    }

    /// Rejects a ringing call on behalf of the callee (`CallEndOutcome::Rejected`).
    pub fn apply_reject(
        &mut self,
        call_id: &str,
        actor_user_id: Uuid,
        now_ms: i64,
    ) -> Result<TerminateOutcome, AppError> {
        self.terminate_ringing(call_id, actor_user_id, false, now_ms)
    }

    /// Cancels a ringing call on behalf of the caller (`CallEndOutcome::Canceled`).
    pub fn apply_cancel(
        &mut self,
        call_id: &str,
        actor_user_id: Uuid,
        now_ms: i64,
    ) -> Result<TerminateOutcome, AppError> {
        self.terminate_ringing(call_id, actor_user_id, true, now_ms)
    }

    /// Terminates an active or ringing call from either participant and computes duration.
    pub fn apply_hangup(
        &mut self,
        call_id: &str,
        actor_user_id: Uuid,
        now_ms: i64,
    ) -> Result<TerminateOutcome, AppError> {
        let session = self.require_session(call_id)?;
        let peer_id = if session.caller_user_id == actor_user_id {
            session.callee_user_id
        } else if session.callee_user_id == actor_user_id {
            session.caller_user_id
        } else {
            return Err(AppError::Forbidden);
        };
        let removed = self.remove_session(call_id).ok_or(AppError::NotFound)?;
        let outcome = if removed.answered_at_ms.is_some() {
            CallEndOutcome::Completed
        } else if actor_user_id == removed.caller_user_id {
            CallEndOutcome::Canceled
        } else {
            CallEndOutcome::Rejected
        };
        Ok(build_terminate_outcome(&removed, peer_id, outcome, now_ms))
    }

    /// Resolves peer target for `CallIceCandidate`, `CallIceRestart`, and `CallMediaStateUpdate`.
    pub fn resolve_media_relay_target(
        &self,
        call_id: &str,
        actor_user_id: Uuid,
    ) -> Result<RelayTarget, AppError> {
        let session = self.require_session(call_id)?;
        if session.caller_user_id == actor_user_id {
            return Ok(RelayTarget {
                user_id: session.callee_user_id,
                device_id: session.callee_winning_device_id,
            });
        }
        if session.callee_user_id == actor_user_id {
            return Ok(RelayTarget {
                user_id: session.caller_user_id,
                device_id: Some(session.caller_device_id),
            });
        }
        Err(AppError::Forbidden)
    }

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

    fn terminate_ringing(
        &mut self,
        call_id: &str,
        actor_user_id: Uuid,
        expect_caller: bool,
        now_ms: i64,
    ) -> Result<TerminateOutcome, AppError> {
        let session = self.require_session(call_id)?;
        let expected_actor = if expect_caller {
            session.caller_user_id
        } else {
            session.callee_user_id
        };
        if expected_actor != actor_user_id {
            return Err(AppError::Forbidden);
        }
        if session.phase != CallPhase::Ringing {
            return Err(AppError::Conflict {
                message: "call is already active".to_owned(),
            });
        }
        let removed = self.remove_session(call_id).ok_or(AppError::NotFound)?;
        let (peer_id, outcome) = if expect_caller {
            (removed.callee_user_id, CallEndOutcome::Canceled)
        } else {
            (removed.caller_user_id, CallEndOutcome::Rejected)
        };
        Ok(build_terminate_outcome(&removed, peer_id, outcome, now_ms))
    }

    fn check_conflict_or_glare(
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
            replaced_call,
            new_call,
        })
    }

    fn require_session(&self, call_id: &str) -> Result<&CallSession, AppError> {
        self.by_call_id.get(call_id).ok_or(AppError::NotFound)
    }

    fn insert_session(&mut self, session: CallSession) {
        self.by_user
            .insert(session.caller_user_id, session.call_id.clone());
        self.by_user
            .insert(session.callee_user_id, session.call_id.clone());
        self.by_call_id.insert(session.call_id.clone(), session);
    }

    fn remove_session(&mut self, call_id: &str) -> Option<CallSession> {
        let removed = self.by_call_id.remove(call_id)?;
        self.by_user.remove(&removed.caller_user_id);
        self.by_user.remove(&removed.callee_user_id);
        Some(removed)
    }
}

fn build_ringing_session(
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
    }
}

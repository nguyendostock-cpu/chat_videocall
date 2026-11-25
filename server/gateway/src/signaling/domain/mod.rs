//! Pure 1-1 call signaling state machine: deterministic glare resolver (`Uuid(a) < Uuid(b)`),
//! busy guard, multi-device ring suppression, and `45s` timeout sweeper (`WP-15`, `US-017`).
//!
//! Functional Core: 0% SQL, 0% HTTP, 0% Tokio, 0% wall-clock I/O.

mod glare_and_timeout;
mod recovery;

use std::collections::HashMap;

use uuid::Uuid;

use chat_common::error::AppError;

use super::outcomes::{
    AnswerOutcome, InviteDecision, RelayTarget, TerminateOutcome, build_terminate_outcome,
};
use super::types::{CallEndOutcome, CallPhase, CallSession, MAX_ACTIVE_CALLS, ValidatedCallInvite};

use glare_and_timeout::build_ringing_session;

/// Deterministic glare tie-breaker (`US-017` AC#2): smaller `Uuid` always wins.
#[must_use]
pub fn resolve_glare_winner(user_a: Uuid, user_b: Uuid) -> Uuid {
    user_a.min(user_b)
}

/// Bounded in-memory registry of active and ringing 1-1 calls.
#[derive(Debug, Default)]
pub struct CallRegistry {
    pub(super) by_call_id: HashMap<String, CallSession>,
    pub(super) by_user: HashMap<Uuid, String>,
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

    /// Releases a 1-1 P2P session after Make-Before-Break cutover to SFU completes
    /// so neither participant remains stuck in `Busy` for future 1-1 calls (`BLK-G3-P3-03`).
    pub fn release_upgraded_call(&mut self, call_id: &str) -> Option<CallSession> {
        self.remove_session(call_id)
    }

    /// Returns `true` when `(user_id, device_id)` owns a ringing caller slot or active P2P device.
    #[must_use]
    pub fn has_device_call(&self, user_id: Uuid, device_id: Uuid) -> bool {
        let Some(call_id) = self.by_user.get(&user_id) else {
            return false;
        };
        self.by_call_id
            .get(call_id)
            .is_some_and(|session| session_matches_disconnect_device(session, user_id, device_id))
    }

    /// Evicts an orphaned ringing (caller) or active (caller/winning callee) P2P call when
    /// `(user_id, device_id)` disconnects abruptly (`HRK-G3-P3-01`).
    pub fn evict_orphaned_call_for_device(
        &mut self,
        user_id: Uuid,
        device_id: Uuid,
        now_ms: i64,
    ) -> Option<TerminateOutcome> {
        let call_id = self.by_user.get(&user_id)?.clone();
        let matches = self
            .by_call_id
            .get(&call_id)
            .is_some_and(|session| session_matches_disconnect_device(session, user_id, device_id));
        if !matches {
            return None;
        }
        let removed = self.remove_session(&call_id)?;
        let peer_id = if removed.caller_user_id == user_id {
            removed.callee_user_id
        } else {
            removed.caller_user_id
        };
        let outcome = if removed.answered_at_ms.is_some() {
            CallEndOutcome::Completed
        } else {
            CallEndOutcome::Canceled
        };
        Some(build_terminate_outcome(&removed, peer_id, outcome, now_ms))
    }

    /// Resolves peer target for `CallIceCandidate`, `CallIceRestart`, and `CallMediaStateUpdate`,
    /// enforcing strict `(user_id, device_id)` ownership (`BLK-W5-03`; nil `device_id` allowed
    /// only for legacy unit tests).
    pub fn resolve_media_relay_target(
        &self,
        call_id: &str,
        actor_user_id: Uuid,
        actor_device_id: Uuid,
    ) -> Result<RelayTarget, AppError> {
        let session = self.require_session(call_id)?;
        if session.caller_user_id == actor_user_id {
            if !actor_device_id.is_nil() && session.caller_device_id != actor_device_id {
                return Err(AppError::Forbidden);
            }
            return Ok(RelayTarget {
                user_id: session.callee_user_id,
                device_id: session.callee_winning_device_id,
            });
        }
        if session.callee_user_id == actor_user_id {
            if let Some(winning_did) = session.callee_winning_device_id
                && !actor_device_id.is_nil()
                && winning_did != actor_device_id
            {
                return Err(AppError::Forbidden);
            }
            return Ok(RelayTarget {
                user_id: session.caller_user_id,
                device_id: Some(session.caller_device_id),
            });
        }
        Err(AppError::Forbidden)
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

    fn require_session(&self, call_id: &str) -> Result<&CallSession, AppError> {
        self.by_call_id.get(call_id).ok_or(AppError::NotFound)
    }

    pub(super) fn insert_session(&mut self, session: CallSession) {
        self.by_user
            .insert(session.caller_user_id, session.call_id.clone());
        self.by_user
            .insert(session.callee_user_id, session.call_id.clone());
        self.by_call_id.insert(session.call_id.clone(), session);
    }

    pub(super) fn remove_session(&mut self, call_id: &str) -> Option<CallSession> {
        let removed = self.by_call_id.remove(call_id)?;
        self.by_user.remove(&removed.caller_user_id);
        self.by_user.remove(&removed.callee_user_id);
        Some(removed)
    }
}

pub(super) fn session_matches_disconnect_device(
    session: &CallSession,
    user_id: Uuid,
    device_id: Uuid,
) -> bool {
    let matches_caller = session.caller_user_id == user_id
        && (device_id.is_nil() || session.caller_device_id == device_id);
    if matches_caller {
        return true;
    }
    session.phase == CallPhase::Active
        && session.callee_user_id == user_id
        && (device_id.is_nil() || session.callee_winning_device_id == Some(device_id))
}

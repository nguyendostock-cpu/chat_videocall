//! Active 1-1 P2P disconnect grace (`20s`), `disconnect_epoch` 4-tuple eviction (`BLK-W5-03`),
//! and `CallIceRestart` resume confirmation for [`CallRegistry`].
//!
//! Functional Core: 0% SQL, 0% HTTP, 0% Tokio, 0% wall-clock I/O.

use uuid::Uuid;

use super::super::outcomes::{
    ReconnectGraceStart, RelayTarget, TerminateOutcome, build_terminate_outcome,
};
use super::super::types::{CallEndOutcome, CallPhase, CallSession};
use super::{CallRegistry, session_matches_disconnect_device};

impl CallRegistry {
    /// Marks `(user_id, device_id)` as reconnecting when it owns an `Active` 1-1 P2P call.
    ///
    /// Increments `disconnect_epoch`, resets `resumed_since_disconnect = false`, records
    /// `reconnecting_device` + `reconnecting_since_ms`, and returns the captured 4-tuple
    /// along with the peer's [`RelayTarget`] for `CallPeerReconnecting` notification.
    pub fn mark_device_reconnecting(
        &mut self,
        user_id: Uuid,
        device_id: Uuid,
        now_ms: i64,
    ) -> Option<ReconnectGraceStart> {
        let call_id = self.by_user.get(&user_id)?.clone();
        let session = self.by_call_id.get_mut(&call_id)?;
        if session.phase != CallPhase::Active
            || !session_matches_active_device(session, user_id, device_id)
        {
            return None;
        }
        session.disconnect_epoch = session.disconnect_epoch.saturating_add(1);
        session.resumed_since_disconnect = false;
        session.reconnecting_device = Some((user_id, device_id));
        session.reconnecting_since_ms = Some(now_ms);
        let peer_relay_target = if session.caller_user_id == user_id {
            RelayTarget {
                user_id: session.callee_user_id,
                device_id: session.callee_winning_device_id,
            }
        } else {
            RelayTarget {
                user_id: session.caller_user_id,
                device_id: Some(session.caller_device_id),
            }
        };
        Some(ReconnectGraceStart {
            call_id: session.call_id.clone(),
            disconnected_user_id: user_id,
            disconnected_device_id: device_id,
            captured_epoch: session.disconnect_epoch,
            peer_relay_target,
        })
    }

    /// Confirms media recovery strictly upon a valid `CallIceRestart` from `(user_id, device_id)`.
    ///
    /// Sets `resumed_since_disconnect = true`, increments `activity_seq`, and clears
    /// `reconnecting_device` / `reconnecting_since_ms` when the reconnecting device resumes.
    pub fn mark_device_resumed(
        &mut self,
        call_id: &str,
        user_id: Uuid,
        device_id: Uuid,
        _now_ms: i64,
    ) -> bool {
        let Some(session) = self.by_call_id.get_mut(call_id) else {
            return false;
        };
        if session.phase != CallPhase::Active
            || !session_matches_active_device(session, user_id, device_id)
        {
            return false;
        }
        session.activity_seq = session.activity_seq.saturating_add(1);
        let matches_reconnecting = session.reconnecting_device.is_some_and(|(u, d)| {
            u == user_id && (device_id.is_nil() || d.is_nil() || d == device_id)
        });
        if matches_reconnecting {
            session.resumed_since_disconnect = true;
            session.reconnecting_device = None;
            session.reconnecting_since_ms = None;
            return true;
        }
        false
    }

    /// Evicts an active 1-1 P2P call by exact 4-tuple `(call_id, user_id, device_id, captured_epoch)`
    /// looking up directly in `self.by_call_id` (NEVER `self.by_user`) to eliminate cross-call
    /// race conditions (`BLK-W5-03`).
    pub fn evict_orphaned_call_by_epoch(
        &mut self,
        call_id: &str,
        user_id: Uuid,
        device_id: Uuid,
        captured_epoch: u64,
        device_online: bool,
        now_ms: i64,
    ) -> Option<TerminateOutcome> {
        let session = self.by_call_id.get(call_id)?;
        if !session_matches_disconnect_device(session, user_id, device_id) {
            return None;
        }
        if session.disconnect_epoch != captured_epoch {
            return None;
        }
        if device_online && session.resumed_since_disconnect {
            return None;
        }
        let removed = self.remove_session(call_id)?;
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

    /// Returns `true` when `(user_id, device_id)` currently owns a `Ringing` caller call slot.
    #[must_use]
    pub fn has_ringing_device_call(&self, user_id: Uuid, device_id: Uuid) -> bool {
        let Some(call_id) = self.by_user.get(&user_id) else {
            return false;
        };
        self.by_call_id.get(call_id).is_some_and(|session| {
            session.phase == CallPhase::Ringing
                && session_matches_disconnect_device(session, user_id, device_id)
        })
    }

    /// Evicts only a `Ringing` 1-1 call owned by `(user_id, device_id)` (preserving `Active`
    /// calls governed by the `20s` epoch grace timer).
    pub fn evict_orphaned_ringing_call_for_device(
        &mut self,
        user_id: Uuid,
        device_id: Uuid,
        now_ms: i64,
    ) -> Option<TerminateOutcome> {
        let call_id = self.by_user.get(&user_id)?.clone();
        let matches = self.by_call_id.get(&call_id).is_some_and(|session| {
            session.phase == CallPhase::Ringing
                && session_matches_disconnect_device(session, user_id, device_id)
        });
        if !matches {
            return None;
        }
        let removed = self.remove_session(&call_id)?;
        let peer_id = if removed.caller_user_id == user_id {
            removed.callee_user_id
        } else {
            removed.caller_user_id
        };
        Some(build_terminate_outcome(
            &removed,
            peer_id,
            CallEndOutcome::Canceled,
            now_ms,
        ))
    }
}

fn session_matches_active_device(session: &CallSession, user_id: Uuid, device_id: Uuid) -> bool {
    if session.caller_user_id == user_id {
        return device_id.is_nil() || session.caller_device_id == device_id;
    }
    if session.callee_user_id == user_id {
        return device_id.is_nil() || session.callee_winning_device_id == Some(device_id);
    }
    false
}

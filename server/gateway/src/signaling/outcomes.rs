//! Pure state-transition outcome types for 1-1 P2P call signaling (`WP-15`, `US-017`).

use uuid::Uuid;

use super::types::{CallEndOutcome, CallEventRecord, CallPhase, CallSession};

/// Result of evaluating an incoming 1-1 `CallInvite` against [`super::CallRegistry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InviteDecision {
    Accepted(CallSession),
    Busy {
        call_id: String,
    },
    GlareIncomingLost {
        winning_call_id: String,
        losing_call_id: String,
    },
    GlareExistingReplaced {
        replaced_call: Box<CallSession>,
        new_call: Box<CallSession>,
    },
}

/// Result of accepting a ringing 1-1 call (`CallAnswer`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerOutcome {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub caller_user_id: Uuid,
    pub caller_device_id: Uuid,
    pub callee_user_id: Uuid,
    pub winning_device_id: Uuid,
}

/// Result of terminating a call via `CallReject`, `CallCancel`, or `CallHangup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminateOutcome {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub caller_user_id: Uuid,
    pub callee_user_id: Uuid,
    pub peer_user_id: Uuid,
    pub was_ringing: bool,
    pub record: CallEventRecord,
}

/// Result of expiring a ringing call after `45s` (`CallTimeout`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeoutOutcome {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub caller_user_id: Uuid,
    pub callee_user_id: Uuid,
    pub record: CallEventRecord,
}

/// Resolved target for forwarding `CallRinging`, ICE candidates, ICE restarts, or media state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayTarget {
    pub user_id: Uuid,
    pub device_id: Option<Uuid>,
}

/// Captured 4-tuple and peer target when an active 1-1 P2P device enters the `20s` grace window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconnectGraceStart {
    pub call_id: String,
    pub disconnected_user_id: Uuid,
    pub disconnected_device_id: Uuid,
    pub captured_epoch: u64,
    pub peer_relay_target: RelayTarget,
}

pub(super) fn build_terminate_outcome(
    removed: &CallSession,
    peer_id: Uuid,
    outcome: CallEndOutcome,
    now_ms: i64,
) -> TerminateOutcome {
    let duration_secs = removed.answered_at_ms.map_or(0, |ans_ms| {
        u64::try_from(now_ms.saturating_sub(ans_ms).max(0)).unwrap_or(0) / 1_000
    });
    TerminateOutcome {
        call_id: removed.call_id.clone(),
        conversation_id: removed.conversation_id,
        caller_user_id: removed.caller_user_id,
        callee_user_id: removed.callee_user_id,
        peer_user_id: peer_id,
        was_ringing: removed.phase == CallPhase::Ringing,
        record: CallEventRecord {
            conversation_id: removed.conversation_id,
            actor_user_id: removed.caller_user_id,
            call_id: removed.call_id.clone(),
            media_kind: removed.media_kind,
            outcome,
            duration_secs,
            started_at_ms: removed.created_at_ms,
            ended_at_ms: now_ms,
        },
    }
}

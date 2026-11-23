//! 1-1 P2P Call Signaling engine (`WP-15`, `US-017`, `US-006`):
//! - `DIRECT` room RBAC, bidirectional `user_blocks` guard, and `CallInitiateUser <= 5/m` GCRA.
//! - Deterministic glare resolver (`Uuid(user_a) < Uuid(user_b)` within `< 500 ms`).
//! - `CallBusy` isolation & multi-device ring suppression (`CallAnsweredElsewhere` + Push cancel).
//! - `45s` ring timeout & `MESSAGE_TYPE_CALL_EVENT` recording (`missed`/`canceled`/`rejected`/`completed`).
//! - Zero-PII `Control`-priority relay for `CallRinging`, `CallIceCandidate`, `CallIceRestart`,
//!   and `CallMediaStateUpdate`.

mod domain;
mod manager;
mod outcomes;
mod redacted;
mod relay;
mod repo;
mod types;

pub use domain::{CallRegistry, resolve_glare_winner};
pub use manager::{CallSignalingDeps, CallSignalingManager, DEFAULT_TIMEOUT_SWEEP_INTERVAL};
pub use outcomes::{AnswerOutcome, InviteDecision, RelayTarget, TerminateOutcome, TimeoutOutcome};
pub use redacted::RedactedSignalSummary;
pub use repo::{
    CallEventRecorder, CallRateLimiter, DirectRoomChecker, FacadeDirectRoomChecker,
    PgDirectRoomChecker, PushPort, SQL_GET_DIRECT_CONVERSATION_TYPE, SQL_IS_BLOCKED_EITHER_WAY,
    SQL_LIST_DIRECT_MEMBERS, SyncEngineCallEventRecorder, WsDeliverer, WsHubDeliverer,
};
pub use types::{
    CallEndOutcome, CallEventRecord, CallPhase, CallSession, DEFAULT_RING_TIMEOUT_MS,
    DirectRoomInfo, GLARE_WINDOW_MS, MAX_ACTIVE_CALLS, MAX_CALL_ID_CHARS, MAX_REASON_CHARS,
    RecordedCallEvent, ValidatedCallAnswer, ValidatedCallInvite, ValidatedIceCandidate,
    ValidatedIceRestart, sanitize_reason,
};

#[cfg(test)]
mod tests;

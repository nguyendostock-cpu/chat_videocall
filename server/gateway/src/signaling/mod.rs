//! 1-1 P2P & Make-Before-Break SFU Call Signaling engine (`WP-15`, `WP-24`, `US-017`, `US-025`, `US-026`):
//! - `DIRECT` room RBAC, bidirectional `user_blocks` guard, and `CallInitiateUser <= 5/m` GCRA.
//! - Deterministic glare resolver (`Uuid(user_a) < Uuid(user_b)` within `< 500 ms`).
//! - `CallBusy` isolation & multi-device ring suppression (`CallAnsweredElsewhere` + Push cancel).
//! - `45s` ring timeout & `MESSAGE_TYPE_CALL_EVENT` recording (`missed`/`canceled`/`rejected`/`completed`).
//! - Zero-PII `Control`-priority relay for `CallRinging`, `CallIceCandidate`, `CallIceRestart`,
//!   and `CallMediaStateUpdate`.
//! - Make-Before-Break P2P -> SFU upgrade (`CallInviteThirdParty` -> `CallUpgradeToSfu`),
//!   clean rollback on decline / `45s` timeout / `RoomCapacityReached`, `SfuControlRequest` ->
//!   `SfuControlResponse`, `SfuEvent`, `< 3s` `kick_participant`, and `ReconnectMedia`.

mod active_calls;
mod domain;
mod manager;
mod outcomes;
mod p2p_lifecycle;
mod redacted;
mod relay;
mod repo;
mod sfu_events;
mod sfu_relay;
mod sfu_repo;
mod sfu_room_registry;
mod sfu_types;
mod sfu_upgrade;
mod sfu_upgrade_delivery;
mod sfu_upgrade_flow;
mod types;

pub use active_calls::{
    ActiveCallsSnapshot, ActiveP2pPhase, ActiveP2pRole, ActiveP2pSnapshot, CandidateSfuRoom,
};
pub use domain::{CallRegistry, resolve_glare_winner};
pub use manager::{CallSignalingDeps, CallSignalingManager, DEFAULT_TIMEOUT_SWEEP_INTERVAL};
pub use outcomes::{
    AnswerOutcome, InviteDecision, ReconnectGraceStart, RelayTarget, TerminateOutcome,
    TimeoutOutcome,
};
pub use redacted::RedactedSignalSummary;
pub use repo::{
    CallEventRecorder, CallRateLimiter, DirectRoomChecker, FacadeDirectRoomChecker,
    PgDirectRoomChecker, PushPort, SQL_GET_DIRECT_CONVERSATION_TYPE, SQL_IS_BLOCKED_EITHER_WAY,
    SQL_LIST_DIRECT_MEMBERS, SyncEngineCallEventRecorder, WsDeliverer, WsHubDeliverer,
};
pub use sfu_repo::{InMemorySfuInviteChecker, PgSfuInviteChecker, SfuInviteChecker};
pub use sfu_types::{
    DEFAULT_RECONNECT_MAX_JITTER_MS, MAX_SFU_JSON_PARAMS_BYTES, MAX_SFU_ROOM_ID_CHARS,
    MAX_SFU_ROOM_PARTICIPANTS, MAX_THIRD_PARTY_INVITES, PendingSfuUpgrade, SfuRoomRecord,
    SfuUpgradeDeps, ValidatedInviteThirdParty, ValidatedSfuControl,
};
pub use sfu_upgrade::{
    SfuUpgradeRegistry, StartPendingUpgradeParams, UpgradeAnswerOutcome, UpgradeRejectOutcome,
};
pub use types::{
    CallEndOutcome, CallEventRecord, CallPhase, CallSession, DEFAULT_ACTIVE_CALL_GRACE_MS,
    DEFAULT_ACTIVE_CALL_GRACE_SECS, DEFAULT_RING_TIMEOUT_MS, DirectRoomInfo, GLARE_WINDOW_MS,
    MAX_ACTIVE_CALLS, MAX_CALL_ID_CHARS, MAX_REASON_CHARS, ParticipantDisconnectState,
    RecordedCallEvent, ValidatedCallAnswer, ValidatedCallInvite, ValidatedIceCandidate,
    ValidatedIceRestart, sanitize_reason,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod sfu_harness_tests;

#[cfg(test)]
mod sfu_upgrade_fixtures;

#[cfg(test)]
mod sfu_upgrade_tests;

#[cfg(test)]
mod sfu_control_tests;

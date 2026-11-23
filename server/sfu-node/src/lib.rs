//! Pure-Rust Zero-Decryption UDP RTP/SRTP SFU node (`chat-sfu-node`, `ADR-009`, `WP-22`).
//!
//! Enforces `#![forbid(unsafe_code)]`, `0` OpenSSL, and `0` payload decryption so media
//! remains end-to-end ready for Phase 4 `SFrame` while keeping `SfuMediaBackend` cleanly
//! replaceable.

#![forbid(unsafe_code)]

pub mod backend;
pub mod metrics;
pub mod room;
pub mod router;
pub mod svc;
pub mod token;

pub use backend::{
    SfuControlAction, SfuControlEnvelope, SfuControlOutcome, SfuEmittedEvent, SfuError,
    SfuEventKind, SfuHealthStatus, SfuLayerSelection, SfuMediaBackend, SfuRoomSpec, SfuRoomSummary,
};
pub use token::{CallJoinTokenClaims, MAX_CALL_JOIN_TOKEN_TTL_SECS, SfuTokenVerifier};

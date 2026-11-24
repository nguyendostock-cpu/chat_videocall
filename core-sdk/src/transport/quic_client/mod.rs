//! `quinn` QUIC transport (`rustls-ring`, `0` OpenSSL), 0-RTT anti-replay guard, and
//! `<= 2.000 ms` automatic WSS fallback coordinator (`US-045`, `ADR-010`).

mod config;
mod connection;
pub mod connector;
pub mod fallback_policy;
pub mod framing;
mod handshake;
mod io_loop;
mod tls;

pub use config::QuicClientConfig;
pub use connection::QuicClientHandle;
pub use connector::{ActiveTransportHandle, TransportConnectOutcome, TransportConnector};
pub use fallback_policy::{
    DEFAULT_QUIC_FALLBACK_DEADLINE_MS, DEFAULT_QUIC_HEAD_START_MS, FallbackRaceAction,
    FallbackRacePolicy, RaceAttemptState, TransportAttemptStatus, TransportConnectDiagnostics,
    TransportMode,
};
pub use framing::{
    CAPABILITY_E2EE_V1, CAPABILITY_QUIC_WEBTRANSPORT, CAPABILITY_SMART_HEARTBEAT,
    QUIC_ALPN_PROTOCOL, ZeroRttDecision, ZeroRttReplayGuard, decode_frame_length,
    encode_length_prefixed_frame, is_zero_rtt_safe_payload, read_framed_envelope,
    validate_zero_rtt_payload, write_framed_envelope,
};
pub use tls::DEFAULT_QUIC_IDLE_TIMEOUT_SECS;

#[cfg(test)]
mod tests;

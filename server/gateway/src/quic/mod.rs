//! Phase 4 `quinn` QUIC UDP transport listener, framing & 0-RTT anti-replay guard (`US-045`, `WP-37`).

mod framing;
mod listener;
mod tls;

pub use framing::{
    decode_frame_length, encode_length_prefixed_frame, is_zero_rtt_safe_payload,
    read_framed_envelope, verify_zero_rtt_frame_safe, write_framed_envelope,
};
pub use listener::{
    METRIC_QUIC_ACTIVE_CONNECTIONS, METRIC_QUIC_WSS_FALLBACK_TOTAL, QuicFrameTransport,
    QuicListener,
};
pub use tls::{build_quic_server_config, generate_self_signed_ed25519_identity};

#[cfg(test)]
mod tests;

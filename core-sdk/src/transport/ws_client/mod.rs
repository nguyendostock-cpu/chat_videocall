//! Binary WebSocket client (`tokio-tungstenite` + `rustls`), `WireEnvelope` + `zstd` level-3
//! codec with 256 KiB frame / 1 MiB zip-bomb caps, `ClientHello`/`ServerHello` handshake,
//! Adaptive Heartbeat (`US-024`), `ServerDraining` jitter, `ForceLogout`, and `correlation_id` pairing.

pub mod adaptive_heartbeat;
mod codec;
mod connection;
mod dispatch;
mod handshake;
mod heartbeat;
mod io_loop;

pub use adaptive_heartbeat::{
    ADAPTIVE_FOREGROUND_DEFAULT_SECS, ADAPTIVE_FOREGROUND_MAX_SECS, ADAPTIVE_FOREGROUND_MIN_SECS,
    ADAPTIVE_MAX_PONG_TIMEOUT_SECS, ADAPTIVE_MIN_STEP_DOWN_SECS, AdaptiveHeartbeatConfig,
    AdaptiveHeartbeatEngine, AdaptiveHeartbeatTracker, BACKGROUND_GRACE_DEFAULT_SECS,
    BACKGROUND_GRACE_MAX_SECS, BACKGROUND_GRACE_MIN_SECS, HeartbeatAction, WsLifecycleState,
    compute_step_down_interval,
};
pub use codec::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES,
    ZSTD_COMPRESS_THRESHOLD_BYTES, ZSTD_COMPRESSION_LEVEL, decode_envelope, decode_envelope_async,
    decompress_zstd_bounded, encode_envelope, encode_envelope_async,
};
pub use connection::{WsClientConfig, WsClientHandle, WsPushEvent, WsTransport};

#[cfg(test)]
mod tests;

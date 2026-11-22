//! Binary WebSocket client (`tokio-tungstenite` + `rustls`), `WireEnvelope` + `zstd` level-3
//! codec with 256 KiB frame / 1 MiB zip-bomb caps, `ClientHello`/`ServerHello` handshake,
//! `Ping`/`Pong`, `ServerDraining` jitter, `ForceLogout`, and `correlation_id` pairing (`WP-07`).

mod codec;
mod connection;
mod handshake;
mod heartbeat;
mod io_loop;

pub use codec::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES,
    ZSTD_COMPRESS_THRESHOLD_BYTES, ZSTD_COMPRESSION_LEVEL, decode_envelope, decode_envelope_async,
    decompress_zstd_bounded, encode_envelope, encode_envelope_async,
};
pub use connection::{WsClientConfig, WsClientHandle, WsPushEvent, WsTransport};

#[cfg(test)]
mod tests;

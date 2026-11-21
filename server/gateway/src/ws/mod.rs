//! Binary WebSocket Hub, session lifecycle, byte-budgeted send queue and Protobuf/zstd codec.

pub mod codec;
pub mod hub;
pub mod send_queue;
pub mod session;

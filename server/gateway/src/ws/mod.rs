//! Binary WebSocket Hub, session lifecycle, byte-budgeted send queue and Protobuf/`zstd` codec.

pub mod codec;
pub mod hub;
pub mod send_queue;
pub mod session;

pub use codec::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES,
    ZSTD_COMPRESS_THRESHOLD_BYTES, ZSTD_COMPRESSION_LEVEL,
};
pub use hub::{
    ConnectionRegistration, DEFAULT_GRACEFUL_SHUTDOWN_TIMEOUT, DEFAULT_SHUTDOWN_DEADLINE_MS,
    DrainReport, FORCE_LOGOUT_CLOSE_DEADLINE, ForceCloseReason, InFlightGuard, MAX_DRAIN_JITTER_MS,
    MIN_DRAIN_JITTER_MS, RegisteredSessionInfo, ShutdownSummary, WsHub,
};
pub use send_queue::{
    DEFAULT_CONN_SEND_CAP_BYTES, EnqueueError, EnqueueOutcome, FramePriority,
    GlobalWsSendBufferBytes, MAX_CONN_SEND_CAP_BYTES, MIN_CONN_SEND_CAP_BYTES, OutboundFrame,
    VPS_2GB_GLOBAL_SEND_CAP_BYTES, VPS_4GB_GLOBAL_SEND_CAP_BYTES, WsSendQueueReceiver,
    WsSendQueueSender, ws_send_queue, ws_send_queue_clamped,
};
pub use session::{
    AllowAllRevocationChecker, AuthenticatedSession, AxumWsTransport, CLIENT_HELLO_TIMEOUT,
    DEFAULT_HEARTBEAT_INTERVAL_SECS, MokaSessionRevocationCache, NoopCommandDispatcher,
    SessionRevocationChecker, WsCommandDispatcher, WsFrameTransport, WsSessionDeps, WsStreamFrame,
    serve_websocket_session, upgrade_ws_connection,
};

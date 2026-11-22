//! Binary WebSocket client (`tokio-tungstenite` + `rustls`), `WireEnvelope` + `zstd` level-3
//! codec with 256 KiB frame / 1 MiB zip-bomb caps, `ClientHello`/`ServerHello` handshake,
//! `Ping`/`Pong`, `ServerDraining` jitter, `ForceLogout`, and `correlation_id` pairing (`WP-07`).

use std::collections::HashMap;
use std::fmt;
use std::io::{Cursor, Read as _};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use chat_proto::v1 as proto;
use chat_proto::v1::{wire_envelope, wire_payload};
use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use prost::Message as _;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tracing::{debug, info, warn};

use crate::secrets::SecretString;
use crate::transport::backoff::compute_drain_reconnect_delay_ms;
use crate::transport::{CoreErrorCode, TransportError};

/// Current supported binary WebSocket protocol version (`US-007` AC#3).
pub const CURRENT_PROTOCOL_VERSION: u32 = 1;
/// Hard ceiling for any single raw WebSocket binary frame on the wire (`256 KiB`).
pub const MAX_WS_FRAME_BYTES: usize = 262_144;
/// Hard ceiling for a decompressed `WirePayload` to defend against zip-bombs (`1 MiB`).
pub const MAX_DECOMPRESSED_BYTES: usize = 1_048_576;
/// Minimum serialized `WirePayload` size in bytes before applying `zstd` compression (`1 KiB`).
pub const ZSTD_COMPRESS_THRESHOLD_BYTES: usize = 1_024;
/// `zstd` compression level mandated by `api-design.md` §2.1 & `ADR-003`.
pub const ZSTD_COMPRESSION_LEVEL: i32 = 3;

const DECOMPRESS_CHUNK_BYTES: usize = 16_384;
const DEFAULT_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_OUTBOUND_QUEUE_CAP: usize = 128;
const DEFAULT_PUSH_CHANNEL_CAP: usize = 256;

static RUSTLS_PROVIDER_INIT: Once = Once::new();

fn ensure_rustls_crypto_provider() {
    RUSTLS_PROVIDER_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Decoded WebSocket binary envelope ready for client dispatch.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedEnvelope {
    pub correlation_id: u64,
    pub sent_at_ms: i64,
    pub payload: proto::WirePayload,
    pub was_compressed: bool,
}

/// Synchronously encodes a `WirePayload` into a binary `WireEnvelope` frame.
///
/// Compresses with `zstd` level `3` when `supports_zstd` is `true` and encoded payload
/// length is `>= 1_024` bytes. Rejects frames exceeding `256 KiB`.
pub fn encode_envelope(
    correlation_id: u64,
    sent_at_ms: i64,
    payload: proto::WirePayload,
    supports_zstd: bool,
) -> Result<Bytes, TransportError> {
    let encoded_len = payload.encoded_len();
    let transport = if supports_zstd && encoded_len >= ZSTD_COMPRESS_THRESHOLD_BYTES {
        let raw_payload = payload.encode_to_vec();
        let compressed =
            zstd::bulk::compress(&raw_payload, ZSTD_COMPRESSION_LEVEL).map_err(|err| {
                TransportError::new(
                    CoreErrorCode::Internal,
                    format!("zstd compression failed: {err}"),
                )
            })?;
        wire_envelope::Transport::ZstdPayload(compressed)
    } else {
        wire_envelope::Transport::Payload(payload)
    };

    let envelope = proto::WireEnvelope {
        correlation_id,
        sent_at_ms,
        transport: Some(transport),
    };
    let wire_bytes = envelope.encode_to_vec();
    if wire_bytes.len() > MAX_WS_FRAME_BYTES {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!(
                "encoded WebSocket frame ({} bytes) exceeds {} byte limit",
                wire_bytes.len(),
                MAX_WS_FRAME_BYTES
            ),
        ));
    }
    Ok(Bytes::from(wire_bytes))
}

/// Asynchronously encodes a `WirePayload`, offloading `zstd` compression for frames `>= 1 KiB`
/// onto `tokio::task::spawn_blocking`.
pub async fn encode_envelope_async(
    correlation_id: u64,
    sent_at_ms: i64,
    payload: proto::WirePayload,
    supports_zstd: bool,
) -> Result<Bytes, TransportError> {
    if supports_zstd && payload.encoded_len() >= ZSTD_COMPRESS_THRESHOLD_BYTES {
        tokio::task::spawn_blocking(move || {
            encode_envelope(correlation_id, sent_at_ms, payload, true)
        })
        .await
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("ws encode blocking task failed: {err}"),
            )
        })?
    } else {
        encode_envelope(correlation_id, sent_at_ms, payload, false)
    }
}

/// Synchronously decodes a raw WebSocket binary frame enforcing the `256 KiB` raw cap and
/// `1 MiB` streaming `zstd` zip-bomb cap.
pub fn decode_envelope(raw: &[u8]) -> Result<DecodedEnvelope, TransportError> {
    if raw.len() > MAX_WS_FRAME_BYTES {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!(
                "inbound WebSocket frame ({} bytes) exceeds {} byte limit",
                raw.len(),
                MAX_WS_FRAME_BYTES
            ),
        ));
    }

    let envelope = proto::WireEnvelope::decode(raw).map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("invalid WireEnvelope protobuf: {err}"),
        )
    })?;
    decode_transport(envelope)
}

/// Asynchronously decodes a raw WebSocket binary frame, offloading `zstd` decompression
/// onto `tokio::task::spawn_blocking`.
pub async fn decode_envelope_async(raw: Bytes) -> Result<DecodedEnvelope, TransportError> {
    if raw.len() > MAX_WS_FRAME_BYTES {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!(
                "inbound WebSocket frame ({} bytes) exceeds {} byte limit",
                raw.len(),
                MAX_WS_FRAME_BYTES
            ),
        ));
    }

    let envelope = proto::WireEnvelope::decode(raw.as_ref()).map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("invalid WireEnvelope protobuf: {err}"),
        )
    })?;

    match envelope.transport {
        Some(wire_envelope::Transport::ZstdPayload(_)) => {
            tokio::task::spawn_blocking(move || decode_transport(envelope))
                .await
                .map_err(|err| {
                    TransportError::new(
                        CoreErrorCode::Internal,
                        format!("ws decode blocking task failed: {err}"),
                    )
                })?
        }
        _ => decode_transport(envelope),
    }
}

fn decode_transport(envelope: proto::WireEnvelope) -> Result<DecodedEnvelope, TransportError> {
    let correlation_id = envelope.correlation_id;
    let sent_at_ms = envelope.sent_at_ms;
    match envelope.transport {
        Some(wire_envelope::Transport::Payload(payload)) => Ok(DecodedEnvelope {
            correlation_id,
            sent_at_ms,
            payload,
            was_compressed: false,
        }),
        Some(wire_envelope::Transport::ZstdPayload(compressed)) => {
            let decompressed = decompress_zstd_bounded(&compressed, MAX_DECOMPRESSED_BYTES)?;
            let payload = proto::WirePayload::decode(decompressed.as_slice()).map_err(|err| {
                TransportError::new(
                    CoreErrorCode::InvalidInput,
                    format!("invalid decompressed WirePayload protobuf: {err}"),
                )
            })?;
            Ok(DecodedEnvelope {
                correlation_id,
                sent_at_ms,
                payload,
                was_compressed: true,
            })
        }
        None => Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "WireEnvelope missing transport payload",
        )),
    }
}

/// Incrementally decompresses a `zstd` buffer while enforcing a hard `max_bytes` ceiling
/// (`Read::take(max_bytes + 1)`) to defeat zip-bombs without large pre-allocations.
pub fn decompress_zstd_bounded(
    compressed: &[u8],
    max_bytes: usize,
) -> Result<Vec<u8>, TransportError> {
    let decoder = zstd::stream::read::Decoder::new(Cursor::new(compressed)).map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("invalid zstd stream header: {err}"),
        )
    })?;

    let limit_plus_one = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX - 1)
        .saturating_add(1);
    let mut limited_reader = decoder.take(limit_plus_one);
    let initial_cap = compressed
        .len()
        .saturating_mul(2)
        .min(max_bytes)
        .min(65_536);
    let mut out = Vec::with_capacity(initial_cap);
    let mut buf = [0_u8; DECOMPRESS_CHUNK_BYTES];

    loop {
        let read_now = limited_reader.read(&mut buf).map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("zstd decompression failed: {err}"),
            )
        })?;
        if read_now == 0 {
            break;
        }
        let next_len = out.len().saturating_add(read_now);
        if next_len > max_bytes {
            return Err(TransportError::new(
                CoreErrorCode::PayloadTooLarge,
                format!("decompressed WebSocket frame exceeds {max_bytes} byte limit"),
            ));
        }
        if let Some(chunk) = buf.get(..read_now) {
            out.extend_from_slice(chunk);
        }
    }

    Ok(out)
}

/// Configuration for opening a binary WebSocket session (`api-design.md` §2.1).
#[derive(Clone)]
pub struct WsClientConfig {
    pub ws_url: String,
    pub access_token: SecretString,
    pub device_id: String,
    pub platform: proto::Platform,
    pub app_version: String,
    pub supports_zstd: bool,
    pub capabilities: Vec<String>,
    pub handshake_timeout: Duration,
    pub request_timeout: Duration,
    pub outbound_queue_capacity: usize,
    pub event_channel_capacity: usize,
}

impl fmt::Debug for WsClientConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsClientConfig")
            .field("ws_url", &self.ws_url)
            .field("access_token", &"[REDACTED]")
            .field("device_id", &self.device_id)
            .field("platform", &self.platform)
            .field("app_version", &self.app_version)
            .field("supports_zstd", &self.supports_zstd)
            .field("capabilities", &self.capabilities)
            .field("handshake_timeout", &self.handshake_timeout)
            .field("request_timeout", &self.request_timeout)
            .finish_non_exhaustive()
    }
}

impl WsClientConfig {
    /// Creates a default `protocol_version = 1` WebSocket configuration with `zstd` enabled.
    #[must_use]
    pub fn new(
        ws_url: impl Into<String>,
        access_token: SecretString,
        device_id: impl Into<String>,
        platform: proto::Platform,
        app_version: impl Into<String>,
    ) -> Self {
        Self {
            ws_url: ws_url.into(),
            access_token,
            device_id: device_id.into(),
            platform,
            app_version: app_version.into(),
            supports_zstd: true,
            capabilities: Vec::new(),
            handshake_timeout: DEFAULT_HANDSHAKE_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            outbound_queue_capacity: DEFAULT_OUTBOUND_QUEUE_CAP,
            event_channel_capacity: DEFAULT_PUSH_CHANNEL_CAP,
        }
    }
}

/// Server-initiated push events delivered on the bounded WS event channel.
#[derive(Debug, Clone, PartialEq)]
pub enum WsPushEvent {
    /// Uncorrelated server push (`MessageDeliver`, `MessageEditedEvent`, `MessageRevokedEvent`,
    /// `ReadReceiptBroadcast`, `ConversationEvent`, `UserBlockSyncEvent`, `TypingIndicator`, calls).
    ServerPush(Box<proto::WirePayload>),
    /// Graceful server shutdown notice (`US-040`) with pre-computed reconnect jitter in
    /// `[reconnect_jitter_min_ms, reconnect_jitter_max_ms]`.
    ServerDraining {
        reconnect_delay_ms: u64,
        shutdown_deadline_ms: u32,
        reason: String,
    },
    /// Immediate forced session revocation (`SESSION_REVOKED` or `SESSION_COMPROMISED`, `US-002`).
    ForceLogout {
        code: CoreErrorCode,
        revoked_session_ver: u32,
        reason: String,
    },
    /// Transport closed or encountered an unrecoverable socket error.
    Disconnected { reason: String },
}

/// Abstract binary WebSocket transport boundary implemented by [`WsClientHandle`] and mockable
/// in `sync/` unit tests.
#[async_trait]
pub trait WsTransport: Send + Sync + fmt::Debug {
    /// Sends a correlated request payload and awaits the matching response payload.
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError>;

    /// Sends a fire-and-forget frame (`correlation_id = 0`, e.g. `BatchReadAck`, `TypingIndicator`).
    async fn send_fire_and_forget(&self, payload: proto::WirePayload)
    -> Result<(), TransportError>;
}

enum OutboundCmd {
    Frame(Bytes),
    Close,
}

type PendingMap = HashMap<u64, oneshot::Sender<Result<proto::WirePayload, TransportError>>>;

/// Connected binary WebSocket session handle with `correlation_id` request/response pairing.
#[derive(Clone)]
pub struct WsClientHandle {
    outbound_tx: mpsc::Sender<OutboundCmd>,
    pending: Arc<Mutex<PendingMap>>,
    next_corr_id: Arc<AtomicU64>,
    server_hello: proto::ServerHello,
    supports_zstd: bool,
    request_timeout: Duration,
}

impl fmt::Debug for WsClientHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsClientHandle")
            .field("negotiated_version", &self.server_hello.negotiated_version)
            .field(
                "heartbeat_interval_secs",
                &self.server_hello.heartbeat_interval_secs,
            )
            .field("supports_zstd", &self.supports_zstd)
            .field("is_closed", &self.outbound_tx.is_closed())
            .finish_non_exhaustive()
    }
}

impl WsClientHandle {
    /// Connects to the WebSocket server (TLS `rustls-tls-webpki-roots` for `wss://`), executes
    /// the mandatory `ClientHello` (`protocol_version = 1`) -> `ServerHello` handshake within
    /// `config.handshake_timeout`, and spawns the bounded background I/O loop.
    pub async fn connect(
        config: WsClientConfig,
    ) -> Result<(Self, mpsc::Receiver<WsPushEvent>), TransportError> {
        ensure_rustls_crypto_provider();

        let (mut ws_stream, _http_resp) = timeout(
            config.handshake_timeout,
            tokio_tungstenite::connect_async(&config.ws_url),
        )
        .await
        .map_err(|_| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "websocket connect timed out",
            )
        })?
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                format!("websocket connect failed: {err}"),
            )
        })?;

        let client_hello = proto::WirePayload {
            body: Some(wire_payload::Body::ClientHello(proto::ClientHello {
                protocol_version: CURRENT_PROTOCOL_VERSION,
                access_token: config.access_token.expose().to_owned(),
                device_id: config.device_id.clone(),
                platform: config.platform as i32,
                app_version: config.app_version.clone(),
                supports_zstd: config.supports_zstd,
                capabilities: config.capabilities.clone(),
            })),
        };
        let hello_bytes =
            encode_envelope_async(1, Utc::now().timestamp_millis(), client_hello, false).await?;
        timeout(
            config.handshake_timeout,
            ws_stream.send(WsMessage::Binary(hello_bytes)),
        )
        .await
        .map_err(|_| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "ClientHello send timed out",
            )
        })?
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                format!("ClientHello send failed: {err}"),
            )
        })?;

        let server_hello = await_server_hello(&mut ws_stream, config.handshake_timeout).await?;

        info!(
            target: "core_sdk::transport::ws_client",
            negotiated_version = server_hello.negotiated_version,
            heartbeat_interval_secs = server_hello.heartbeat_interval_secs,
            server_ttl_days = server_hello.server_ttl_days,
            "websocket handshake completed"
        );

        let (outbound_tx, outbound_rx) = mpsc::channel(config.outbound_queue_capacity.max(8));
        let (push_tx, push_rx) = mpsc::channel(config.event_channel_capacity.max(16));
        let pending: Arc<Mutex<PendingMap>> = Arc::new(Mutex::new(HashMap::new()));

        let loop_pending = Arc::clone(&pending);
        let loop_outbound = outbound_tx.clone();
        let supports_zstd = config.supports_zstd;

        tokio::spawn(async move {
            run_ws_io_loop(
                ws_stream,
                outbound_rx,
                loop_outbound,
                push_tx,
                loop_pending,
                supports_zstd,
            )
            .await;
        });

        let handle = Self {
            outbound_tx,
            pending,
            next_corr_id: Arc::new(AtomicU64::new(2)), // 1 used by ClientHello
            server_hello,
            supports_zstd,
            request_timeout: config.request_timeout,
        };

        Ok((handle, push_rx))
    }

    /// Returns the `ServerHello` metadata negotiated during the handshake.
    #[must_use]
    pub const fn server_hello(&self) -> &proto::ServerHello {
        &self.server_hello
    }

    /// Sends an application-level `Ping` frame and awaits the paired `Pong`.
    pub async fn send_ping(&self, seq: u64) -> Result<proto::Pong, TransportError> {
        let reply = self
            .send_request(proto::WirePayload {
                body: Some(wire_payload::Body::Ping(proto::Ping { seq })),
            })
            .await?;
        match reply.body {
            Some(wire_payload::Body::Pong(pong)) => Ok(pong),
            _ => Err(TransportError::new(
                CoreErrorCode::Internal,
                "unexpected reply payload for Ping",
            )),
        }
    }

    /// Gracefully requests closure of the underlying WebSocket session.
    pub async fn close(&self) {
        let _ = self.outbound_tx.send(OutboundCmd::Close).await;
    }

    fn insert_pending(
        &self,
        corr_id: u64,
        tx: oneshot::Sender<Result<proto::WirePayload, TransportError>>,
    ) -> Result<(), TransportError> {
        let mut guard = self.pending.lock().map_err(|_| {
            TransportError::new(CoreErrorCode::Internal, "ws pending map lock poisoned")
        })?;
        guard.insert(corr_id, tx);
        Ok(())
    }

    fn remove_pending(&self, corr_id: u64) {
        if let Ok(mut guard) = self.pending.lock() {
            guard.remove(&corr_id);
        }
    }
}

#[async_trait]
impl WsTransport for WsClientHandle {
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        let corr_id = self.next_corr_id.fetch_add(1, Ordering::Relaxed).max(1);
        let wire_bytes = encode_envelope_async(
            corr_id,
            Utc::now().timestamp_millis(),
            payload,
            self.supports_zstd,
        )
        .await?;

        let (reply_tx, reply_rx) = oneshot::channel();
        self.insert_pending(corr_id, reply_tx)?;

        if self
            .outbound_tx
            .send(OutboundCmd::Frame(wire_bytes))
            .await
            .is_err()
        {
            self.remove_pending(corr_id);
            return Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "websocket outbound channel closed",
            ));
        }

        match timeout(self.request_timeout, reply_rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "websocket disconnected while awaiting response",
            )),
            Err(_) => {
                self.remove_pending(corr_id);
                Err(TransportError::new(
                    CoreErrorCode::ServiceUnavailable,
                    format!("websocket request {corr_id} timed out"),
                ))
            }
        }
    }

    async fn send_fire_and_forget(
        &self,
        payload: proto::WirePayload,
    ) -> Result<(), TransportError> {
        let wire_bytes = encode_envelope_async(
            0,
            Utc::now().timestamp_millis(),
            payload,
            self.supports_zstd,
        )
        .await?;
        self.outbound_tx
            .send(OutboundCmd::Frame(wire_bytes))
            .await
            .map_err(|_| {
                TransportError::new(
                    CoreErrorCode::ServiceUnavailable,
                    "websocket outbound channel closed",
                )
            })
    }
}

async fn await_server_hello<S>(
    ws_stream: &mut S,
    handshake_timeout: Duration,
) -> Result<proto::ServerHello, TransportError>
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let next_msg = timeout(handshake_timeout, ws_stream.next())
        .await
        .map_err(|_| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "ServerHello handshake timed out",
            )
        })?
        .ok_or_else(|| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "websocket closed before ServerHello",
            )
        })?
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                format!("websocket error during handshake: {err}"),
            )
        })?;

    let raw = match next_msg {
        WsMessage::Binary(bytes) => bytes,
        WsMessage::Close(frame) => {
            let reason = frame.map_or_else(
                || "server closed websocket during handshake".to_owned(),
                |f| format!("server closed websocket ({}): {}", f.code, f.reason),
            );
            return Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                reason,
            ));
        }
        WsMessage::Text(_) => {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "unexpected text frame during binary websocket handshake",
            ));
        }
        _ => {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "unexpected control frame before ServerHello",
            ));
        }
    };

    let decoded = decode_envelope_async(raw).await?;
    match decoded.payload.body {
        Some(wire_payload::Body::ServerHello(hello)) => Ok(hello),
        Some(wire_payload::Body::ErrorFrame(err)) => Err(TransportError::from_error_frame(&err)),
        Some(wire_payload::Body::ForceLogout(logout)) => {
            let code = CoreErrorCode::from_proto_i32(logout.code);
            Err(TransportError::new(code, logout.reason).with_retryable(false))
        }
        _ => Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "first server frame was not ServerHello",
        )),
    }
}

async fn run_ws_io_loop<S>(
    ws_stream: S,
    mut outbound_rx: mpsc::Receiver<OutboundCmd>,
    self_outbound_tx: mpsc::Sender<OutboundCmd>,
    push_tx: mpsc::Sender<WsPushEvent>,
    pending: Arc<Mutex<PendingMap>>,
    supports_zstd: bool,
) where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (mut sink, mut stream) = ws_stream.split();

    let disconnect_reason = loop {
        tokio::select! {
            maybe_cmd = outbound_rx.recv() => {
                match maybe_cmd {
                    Some(OutboundCmd::Frame(bytes)) => {
                        if let Err(err) = sink.send(WsMessage::Binary(bytes)).await {
                            break format!("websocket write error: {err}");
                        }
                    }
                    Some(OutboundCmd::Close) | None => {
                        let _ = sink.send(WsMessage::Close(None)).await;
                        break "closed by client".to_owned();
                    }
                }
            }
            maybe_frame = stream.next() => {
                match maybe_frame {
                    Some(Ok(WsMessage::Binary(raw))) => {
                        let decoded = match decode_envelope_async(raw).await {
                            Ok(env) => env,
                            Err(err) => {
                                warn!(
                                    target: "core_sdk::transport::ws_client",
                                    error_code = err.code().as_str(),
                                    "closing websocket after invalid/oversized inbound frame"
                                );
                                let _ = sink.send(WsMessage::Close(None)).await;
                                break err.to_string();
                            }
                        };
                        let should_stop = dispatch_inbound_envelope(
                            decoded,
                            &pending,
                            &self_outbound_tx,
                            &push_tx,
                            supports_zstd,
                        )
                        .await;
                        if should_stop {
                            let _ = sink.send(WsMessage::Close(None)).await;
                            break "force logout received".to_owned();
                        }
                    }
                    Some(Ok(WsMessage::Ping(data))) => {
                        if let Err(err) = sink.send(WsMessage::Pong(data)).await {
                            break format!("websocket pong error: {err}");
                        }
                    }
                    Some(Ok(WsMessage::Pong(_) | WsMessage::Frame(_))) => {}
                    Some(Ok(WsMessage::Text(_))) => {
                        let _ = sink.send(WsMessage::Close(None)).await;
                        break "unexpected text frame on binary websocket".to_owned();
                    }
                    Some(Ok(WsMessage::Close(frame))) => {
                        break frame.map_or_else(
                            || "server closed websocket".to_owned(),
                            |f| format!("server closed websocket ({}): {}", f.code, f.reason),
                        );
                    }
                    Some(Err(err)) => {
                        break format!("websocket read error: {err}");
                    }
                    None => {
                        break "websocket stream closed".to_owned();
                    }
                }
            }
        }
    };

    fail_all_pending(&pending, &disconnect_reason);
    let _ = push_tx
        .send(WsPushEvent::Disconnected {
            reason: disconnect_reason,
        })
        .await;
}

async fn dispatch_inbound_envelope(
    decoded: DecodedEnvelope,
    pending: &Arc<Mutex<PendingMap>>,
    outbound_tx: &mpsc::Sender<OutboundCmd>,
    push_tx: &mpsc::Sender<WsPushEvent>,
    supports_zstd: bool,
) -> bool {
    match decoded.payload.body {
        Some(wire_payload::Body::Ping(ping)) => {
            debug!(
                target: "core_sdk::transport::ws_client",
                seq = ping.seq,
                "responding to application Ping with Pong"
            );
            let pong_payload = proto::WirePayload {
                body: Some(wire_payload::Body::Pong(proto::Pong {
                    seq: ping.seq,
                    server_time_ms: Utc::now().timestamp_millis(),
                })),
            };
            if let Ok(wire) = encode_envelope_async(
                decoded.correlation_id,
                Utc::now().timestamp_millis(),
                pong_payload,
                supports_zstd,
            )
            .await
            {
                let _ = outbound_tx.try_send(OutboundCmd::Frame(wire));
            }
            false
        }
        Some(wire_payload::Body::ServerDraining(draining)) => {
            let delay_ms = compute_drain_reconnect_delay_ms(
                draining.reconnect_jitter_min_ms,
                draining.reconnect_jitter_max_ms,
            );
            info!(
                target: "core_sdk::transport::ws_client",
                reconnect_delay_ms = delay_ms,
                shutdown_deadline_ms = draining.shutdown_deadline_ms,
                "received ServerDraining notice"
            );
            let _ = push_tx
                .send(WsPushEvent::ServerDraining {
                    reconnect_delay_ms: delay_ms,
                    shutdown_deadline_ms: draining.shutdown_deadline_ms,
                    reason: draining.reason,
                })
                .await;
            false
        }
        Some(wire_payload::Body::ForceLogout(logout)) => {
            let code = CoreErrorCode::from_proto_i32(logout.code);
            warn!(
                target: "core_sdk::transport::ws_client",
                error_code = code.as_str(),
                revoked_session_ver = logout.revoked_session_ver,
                "received ForceLogout from server"
            );
            let _ = push_tx
                .send(WsPushEvent::ForceLogout {
                    code,
                    revoked_session_ver: logout.revoked_session_ver,
                    reason: logout.reason,
                })
                .await;
            true
        }
        Some(wire_payload::Body::ErrorFrame(err)) if decoded.correlation_id > 0 => {
            if let Some(waiter) = take_pending(pending, decoded.correlation_id) {
                let _ = waiter.send(Err(TransportError::from_error_frame(&err)));
            } else {
                let _ = push_tx
                    .send(WsPushEvent::ServerPush(Box::new(proto::WirePayload {
                        body: Some(wire_payload::Body::ErrorFrame(err)),
                    })))
                    .await;
            }
            false
        }
        _ => {
            if decoded.correlation_id > 0
                && let Some(waiter) = take_pending(pending, decoded.correlation_id)
            {
                let _ = waiter.send(Ok(decoded.payload));
                return false;
            }
            let _ = push_tx
                .send(WsPushEvent::ServerPush(Box::new(decoded.payload)))
                .await;
            false
        }
    }
}

fn take_pending(
    pending: &Arc<Mutex<PendingMap>>,
    corr_id: u64,
) -> Option<oneshot::Sender<Result<proto::WirePayload, TransportError>>> {
    pending
        .lock()
        .ok()
        .and_then(|mut guard| guard.remove(&corr_id))
}

fn fail_all_pending(pending: &Arc<Mutex<PendingMap>>, reason: &str) {
    if let Ok(mut guard) = pending.lock() {
        for (_, waiter) in guard.drain() {
            let _ = waiter.send(Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                reason.to_owned(),
            )));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bytes::Bytes;
    use chat_proto::v1 as proto;
    use chat_proto::v1::{wire_envelope, wire_payload};
    use futures_util::{SinkExt as _, StreamExt as _};
    use prost::Message as _;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    use crate::secrets::SecretString;
    use crate::transport::CoreErrorCode;

    use super::{
        CURRENT_PROTOCOL_VERSION, MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES, WsClientConfig,
        WsClientHandle, WsPushEvent, WsTransport as _, ZSTD_COMPRESSION_LEVEL, decode_envelope,
        decode_envelope_async, encode_envelope, encode_envelope_async,
    };

    fn make_text_payload(len: usize) -> proto::WirePayload {
        proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageRequest(
                proto::SendMessageRequest {
                    conversation_id: "conv-1".to_owned(),
                    client_msg_id: "cli-1".to_owned(),
                    msg_type: proto::MessageType::Text as i32,
                    body_text: "x".repeat(len),
                    ..proto::SendMessageRequest::default()
                },
            )),
        }
    }

    #[test]
    fn codec_compresses_at_1024_bytes_and_rejects_oversized_and_zip_bomb_frames() {
        // Arrange
        let small = make_text_payload(64);
        let large = make_text_payload(4_096);
        let oversized_raw = vec![0_u8; MAX_WS_FRAME_BYTES + 1];
        let zip_bomb_plain = vec![0_u8; MAX_DECOMPRESSED_BYTES + 4_096];
        let zip_bomb_compressed =
            zstd::bulk::compress(&zip_bomb_plain, ZSTD_COMPRESSION_LEVEL).expect("compress bomb");
        assert!(zip_bomb_compressed.len() < MAX_WS_FRAME_BYTES);
        let zip_bomb_wire = proto::WireEnvelope {
            correlation_id: 9,
            sent_at_ms: 1_700_000_000_000,
            transport: Some(wire_envelope::Transport::ZstdPayload(zip_bomb_compressed)),
        }
        .encode_to_vec();

        // Act
        let small_wire = encode_envelope(1, 100, small.clone(), true).expect("encode small");
        let large_wire = encode_envelope(2, 200, large.clone(), true).expect("encode large");
        let small_dec = decode_envelope(&small_wire).expect("decode small");
        let large_dec = decode_envelope(&large_wire).expect("decode large");
        let oversized_err = decode_envelope(&oversized_raw).expect_err("reject > 256 KiB");
        let bomb_err = decode_envelope(&zip_bomb_wire).expect_err("reject > 1 MiB zip bomb");

        // Assert
        assert!(!small_dec.was_compressed);
        assert_eq!(small_dec.payload, small);
        assert!(large_dec.was_compressed);
        assert!(large_wire.len() < 512);
        assert_eq!(large_dec.payload, large);
        assert_eq!(oversized_err.code(), CoreErrorCode::PayloadTooLarge);
        assert_eq!(bomb_err.code(), CoreErrorCode::PayloadTooLarge);
    }

    fn expect_binary_frame(msg: WsMessage) -> Bytes {
        let maybe_bin = match msg {
            WsMessage::Binary(raw) => Some(raw),
            _ => None,
        };
        maybe_bin.expect("expected binary WebSocket frame")
    }

    async fn send_mock_frame<S>(ws: &mut S, corr_id: u64, ts_ms: i64, body: wire_payload::Body)
    where
        S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
    {
        let wire = encode_envelope_async(
            corr_id,
            ts_ms,
            proto::WirePayload { body: Some(body) },
            true,
        )
        .await
        .expect("encode mock frame");
        ws.send(WsMessage::Binary(wire))
            .await
            .expect("send mock frame");
    }

    async fn run_mock_ws_server(listener: TcpListener) {
        let (tcp, _) = listener.accept().await.expect("accept");
        let mut ws = tokio_tungstenite::accept_async(tcp)
            .await
            .expect("accept ws");

        let first_raw = expect_binary_frame(ws.next().await.expect("hello frame").expect("ws ok"));
        let decoded = decode_envelope_async(first_raw)
            .await
            .expect("decode hello");
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::ClientHello(ref h))
                if h.protocol_version == CURRENT_PROTOCOL_VERSION
                    && h.access_token == "jwt-secret-123"
                    && h.supports_zstd
        ));

        send_mock_frame(
            &mut ws,
            decoded.correlation_id,
            1_700_000_000_000,
            wire_payload::Body::ServerHello(proto::ServerHello {
                negotiated_version: CURRENT_PROTOCOL_VERSION,
                server_time_ms: 1_700_000_000_000,
                heartbeat_interval_secs: 45,
                max_text_bytes: 16_384,
                max_ws_frame_bytes: 262_144,
                server_ttl_days: 14,
            }),
        )
        .await;

        let ping_raw = expect_binary_frame(ws.next().await.expect("ping").expect("ws ok"));
        let ping_dec = decode_envelope_async(ping_raw).await.expect("decode ping");
        let maybe_seq = match ping_dec.payload.body {
            Some(wire_payload::Body::Ping(p)) => Some(p.seq),
            _ => None,
        };
        let ping_seq = maybe_seq.expect("expected Ping payload");
        send_mock_frame(
            &mut ws,
            ping_dec.correlation_id,
            1_700_000_000_100,
            wire_payload::Body::Pong(proto::Pong {
                seq: ping_seq,
                server_time_ms: 1_700_000_000_100,
            }),
        )
        .await;

        let req_raw = expect_binary_frame(ws.next().await.expect("req").expect("ws ok"));
        let req_dec = decode_envelope_async(req_raw).await.expect("decode req");
        send_mock_frame(
            &mut ws,
            req_dec.correlation_id,
            1_700_000_000_200,
            wire_payload::Body::ErrorFrame(proto::ErrorFrame {
                code: proto::ErrorCode::Forbidden as i32,
                message: "blocked".to_owned(),
                retry_after_ms: 0,
                is_retryable: false,
            }),
        )
        .await;

        send_mock_frame(
            &mut ws,
            0,
            1_700_000_000_300,
            wire_payload::Body::ServerDraining(proto::ServerDraining {
                reconnect_jitter_min_ms: 1_000,
                reconnect_jitter_max_ms: 5_000,
                shutdown_deadline_ms: 25_000,
                reason: "deploy".to_owned(),
            }),
        )
        .await;

        send_mock_frame(
            &mut ws,
            0,
            1_700_000_000_400,
            wire_payload::Body::ForceLogout(proto::ForceLogout {
                code: proto::ErrorCode::SessionRevoked as i32,
                revoked_session_ver: 2,
                reason: "device revoked".to_owned(),
            }),
        )
        .await;
    }

    #[tokio::test]
    async fn ws_client_completes_handshake_pairs_correlation_handles_ping_draining_and_force_logout()
     {
        // Arrange: start local mock binary WS server
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let server_task = tokio::spawn(run_mock_ws_server(listener));

        let cfg = WsClientConfig::new(
            format!("ws://{addr}/v1/ws"),
            SecretString::new("jwt-secret-123"),
            "dev-uuid-1",
            proto::Platform::Windows,
            "0.1.0",
        );

        // Act
        let (client, mut push_rx) = WsClientHandle::connect(cfg).await.expect("ws connect");
        let pong = client.send_ping(77).await.expect("pong");
        let forbidden_err = client
            .send_request(make_text_payload(32))
            .await
            .expect_err("must receive mapped FORBIDDEN ErrorFrame");

        let ev_drain = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
            .await
            .expect("drain timeout")
            .expect("drain event");
        let ev_logout = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
            .await
            .expect("logout timeout")
            .expect("logout event");

        server_task.await.expect("server task");

        // Assert
        assert_eq!(client.server_hello().negotiated_version, 1);
        assert_eq!(client.server_hello().heartbeat_interval_secs, 45);
        assert_eq!(pong.seq, 77);
        assert_eq!(forbidden_err.code(), CoreErrorCode::Forbidden);
        assert!(!forbidden_err.is_retryable());
        assert!(matches!(
            ev_drain,
            WsPushEvent::ServerDraining {
                reconnect_delay_ms,
                shutdown_deadline_ms: 25_000,
                ..
            } if (1_000..=5_000).contains(&reconnect_delay_ms)
        ));
        assert!(matches!(
            ev_logout,
            WsPushEvent::ForceLogout {
                code: CoreErrorCode::SessionRevoked,
                revoked_session_ver: 2,
                ..
            }
        ));
        let bomb_plain = vec![b'B'; MAX_DECOMPRESSED_BYTES + 1];
        let bomb_zstd =
            zstd::bulk::compress(&bomb_plain, ZSTD_COMPRESSION_LEVEL).expect("compress");
        let bomb_wire = Bytes::from(
            proto::WireEnvelope {
                correlation_id: 5,
                sent_at_ms: 1,
                transport: Some(wire_envelope::Transport::ZstdPayload(bomb_zstd)),
            }
            .encode_to_vec(),
        );
        let async_bomb = decode_envelope_async(bomb_wire)
            .await
            .expect_err("async zip bomb rejected");
        assert_eq!(async_bomb.code(), CoreErrorCode::PayloadTooLarge);
    }
}

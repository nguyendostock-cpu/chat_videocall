//! Binary WebSocket session configuration and `correlation_id` request/response handle.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use chat_proto::v1 as proto;
use chrono::Utc;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use tracing::info;

use crate::secrets::SecretString;
use crate::transport::smart_heartbeat::SmartHeartbeatTracker;
use crate::transport::{CoreErrorCode, TransportError};

use super::adaptive_heartbeat::{
    ADAPTIVE_FOREGROUND_MAX_SECS, ADAPTIVE_FOREGROUND_MIN_SECS, AdaptiveHeartbeatConfig,
    AdaptiveHeartbeatTracker, WsLifecycleState,
};
use super::codec::encode_envelope_async;
use super::handshake::{
    await_server_hello, ensure_rustls_crypto_provider, normalize_heartbeat_interval,
    open_ws_socket, send_client_hello,
};
use super::io_loop::{WsIoLoopCtx, run_ws_io_loop};

const DEFAULT_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_OUTBOUND_QUEUE_CAP: usize = 128;
const DEFAULT_PUSH_CHANNEL_CAP: usize = 256;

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
    pub adaptive_heartbeat: Option<AdaptiveHeartbeatConfig>,
    pub heartbeat_tracker: Option<Arc<AdaptiveHeartbeatTracker>>,
    pub smart_heartbeat_tracker: Option<Arc<SmartHeartbeatTracker>>,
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
            adaptive_heartbeat: None,
            heartbeat_tracker: None,
            smart_heartbeat_tracker: None,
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

pub(super) enum OutboundCmd {
    Frame(Bytes),
    SetLifecycle {
        state: WsLifecycleState,
        has_active_call: bool,
    },
    Close,
}

pub(super) type PendingMap =
    HashMap<u64, oneshot::Sender<Result<proto::WirePayload, TransportError>>>;

/// Connected binary WebSocket session handle with `correlation_id` request/response pairing.
#[derive(Clone)]
pub struct WsClientHandle {
    outbound_tx: mpsc::Sender<OutboundCmd>,
    pending: Arc<Mutex<PendingMap>>,
    next_corr_id: Arc<AtomicU64>,
    server_hello: proto::ServerHello,
    supports_zstd: bool,
    request_timeout: Duration,
    heartbeat_tracker: Arc<AdaptiveHeartbeatTracker>,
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
        let mut ws_stream = open_ws_socket(&config).await?;
        send_client_hello(&mut ws_stream, &config).await?;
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

        let heartbeat_config = if let Some(cfg) = config.adaptive_heartbeat {
            cfg
        } else {
            let server_dur = normalize_heartbeat_interval(server_hello.heartbeat_interval_secs);
            AdaptiveHeartbeatConfig {
                foreground_interval: server_dur.clamp(
                    Duration::from_secs(ADAPTIVE_FOREGROUND_MIN_SECS),
                    Duration::from_secs(ADAPTIVE_FOREGROUND_MAX_SECS),
                ),
                ..AdaptiveHeartbeatConfig::default()
            }
        };
        let heartbeat_tracker = config.heartbeat_tracker.unwrap_or_else(|| {
            Arc::new(AdaptiveHeartbeatTracker::new(
                heartbeat_config.foreground_interval,
                heartbeat_config.min_step_down_interval,
            ))
        });

        let loop_ctx = WsIoLoopCtx {
            self_outbound_tx: outbound_tx.clone(),
            push_tx,
            pending: Arc::clone(&pending),
            supports_zstd: config.supports_zstd,
            heartbeat_config,
            heartbeat_tracker: Arc::clone(&heartbeat_tracker),
            smart_heartbeat_tracker: config.smart_heartbeat_tracker,
        };
        tokio::spawn(run_ws_io_loop(ws_stream, outbound_rx, loop_ctx));

        Ok((
            Self {
                outbound_tx,
                pending,
                next_corr_id: Arc::new(AtomicU64::new(2)), // 1 used by ClientHello
                server_hello,
                supports_zstd: config.supports_zstd,
                request_timeout: config.request_timeout,
                heartbeat_tracker,
            },
            push_rx,
        ))
    }

    /// Returns the `ServerHello` metadata negotiated during the handshake.
    #[must_use]
    pub const fn server_hello(&self) -> &proto::ServerHello {
        &self.server_hello
    }

    /// Updates app foreground/background lifecycle state for Adaptive Heartbeat (`US-024`).
    pub async fn set_lifecycle_state(&self, state: WsLifecycleState, has_active_call: bool) {
        let _ = self
            .outbound_tx
            .send(OutboundCmd::SetLifecycle {
                state,
                has_active_call,
            })
            .await;
    }

    /// Returns the current Adaptive Heartbeat interval (reflecting any early NAT cut step-down).
    #[must_use]
    pub fn current_heartbeat_interval(&self) -> Duration {
        self.heartbeat_tracker.current_interval()
    }

    /// Returns the shared [`AdaptiveHeartbeatTracker`] for cross-reconnect cadence continuity.
    #[must_use]
    pub fn heartbeat_tracker(&self) -> Arc<AdaptiveHeartbeatTracker> {
        Arc::clone(&self.heartbeat_tracker)
    }

    /// Returns `true` once the background WS I/O loop has exited (0 active timers/sockets).
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.outbound_tx.is_closed()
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

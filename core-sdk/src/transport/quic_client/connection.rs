//! `WsTransport`-compatible [`QuicClientHandle`] backed by `quinn` (`rustls-ring`, `0` OpenSSL).

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use tracing::info;

use crate::transport::smart_heartbeat::SmartHeartbeatTracker;
use crate::transport::ws_client::{
    WsLifecycleState, WsPushEvent, WsTransport, encode_envelope_async,
};
use crate::transport::{CoreErrorCode, TransportError};

use super::config::QuicClientConfig;
use super::framing::ZeroRttReplayGuard;
use super::handshake::{
    await_server_hello, create_client_endpoint, establish_quic_connection, open_and_handshake,
};
use super::io_loop::{QuicIoLoopCtx, QuicOutboundCmd, QuicPendingMap, run_quic_io_loop};
use super::tls::{QuicTlsBuildOpts, build_quinn_client_config};

/// Connected `quinn` QUIC transport handle implementing [`WsTransport`] (`US-045`).
#[derive(Clone)]
pub struct QuicClientHandle {
    outbound_tx: mpsc::Sender<QuicOutboundCmd>,
    pending: Arc<Mutex<QuicPendingMap>>,
    next_corr_id: Arc<AtomicU64>,
    server_hello: proto::ServerHello,
    supports_zstd: bool,
    request_timeout: Duration,
    used_zero_rtt: bool,
    replay_guard: Arc<ZeroRttReplayGuard>,
    heartbeat_tracker: Arc<SmartHeartbeatTracker>,
    _endpoint: quinn::Endpoint,
}

impl fmt::Debug for QuicClientHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuicClientHandle")
            .field("negotiated_version", &self.server_hello.negotiated_version)
            .field("used_zero_rtt", &self.used_zero_rtt)
            .field(
                "handshake_confirmed",
                &self.replay_guard.is_handshake_confirmed(),
            )
            .field("is_closed", &self.outbound_tx.is_closed())
            .finish_non_exhaustive()
    }
}

impl QuicClientHandle {
    /// Connects over `quinn` QUIC (UDP + TLS 1.3 `rustls-ring`), enforces the 0-RTT anti-replay
    /// guard during handshake, completes `ClientHello` -> `ServerHello`, and spawns the I/O loop.
    pub async fn connect(
        config: QuicClientConfig,
    ) -> Result<(Self, mpsc::Receiver<WsPushEvent>), TransportError> {
        let tls_opts = QuicTlsBuildOpts {
            alpn_protocol: config.alpn_protocol.clone(),
            enable_zero_rtt: config.enable_zero_rtt,
            idle_timeout: config.idle_timeout,
            custom_root_certs_der: config.custom_root_certs_der.clone(),
            session_store: config.session_store.clone(),
        };
        let client_cfg = build_quinn_client_config(&tls_opts)?;
        let endpoint = create_client_endpoint(config.server_addr, client_cfg)?;

        let replay_guard = Arc::new(ZeroRttReplayGuard::new(config.enable_zero_rtt));
        let (connection, used_zero_rtt, zero_rtt_waiter) =
            establish_quic_connection(&endpoint, &config).await?;
        let (send, mut recv) =
            open_and_handshake(&connection, &config, &replay_guard, zero_rtt_waiter).await?;
        let server_hello = await_server_hello(&mut recv, config.connect_timeout).await?;
        replay_guard.mark_handshake_confirmed();

        info!(
            target: "core_sdk::transport::quic_client",
            negotiated_version = server_hello.negotiated_version,
            used_zero_rtt,
            "QUIC handshake completed"
        );

        let (outbound_tx, outbound_rx) = mpsc::channel(config.outbound_queue_capacity.max(8));
        let (push_tx, push_rx) = mpsc::channel(config.event_channel_capacity.max(16));
        let pending: Arc<Mutex<QuicPendingMap>> = Arc::new(Mutex::new(HashMap::new()));
        let hb_cfg = config.smart_heartbeat.unwrap_or_default();
        let hb_tracker = config.smart_heartbeat_tracker.unwrap_or_else(|| {
            Arc::new(SmartHeartbeatTracker::new(
                hb_cfg,
                &config.network_profile_key,
            ))
        });

        let loop_ctx = QuicIoLoopCtx {
            connection,
            self_outbound_tx: outbound_tx.clone(),
            push_tx,
            pending: Arc::clone(&pending),
            supports_zstd: config.supports_zstd,
            heartbeat_config: hb_cfg,
            heartbeat_tracker: Arc::clone(&hb_tracker),
            network_profile_key: config.network_profile_key,
        };
        tokio::spawn(run_quic_io_loop(send, recv, outbound_rx, loop_ctx));

        Ok((
            Self {
                outbound_tx,
                pending,
                next_corr_id: Arc::new(AtomicU64::new(2)),
                server_hello,
                supports_zstd: config.supports_zstd,
                request_timeout: config.request_timeout,
                used_zero_rtt,
                replay_guard,
                heartbeat_tracker: hb_tracker,
                _endpoint: endpoint,
            },
            push_rx,
        ))
    }

    /// Returns the `ServerHello` negotiated during the QUIC handshake.
    #[must_use]
    pub const fn server_hello(&self) -> &proto::ServerHello {
        &self.server_hello
    }

    /// Returns `true` if 0-RTT early data was accepted on this QUIC connection.
    #[must_use]
    pub const fn used_zero_rtt(&self) -> bool {
        self.used_zero_rtt
    }

    /// Returns the 0-RTT anti-replay guard attached to this session.
    #[must_use]
    pub fn replay_guard(&self) -> Arc<ZeroRttReplayGuard> {
        Arc::clone(&self.replay_guard)
    }

    /// Returns the current Mars Smart Heartbeat interval.
    #[must_use]
    pub fn current_heartbeat_interval(&self) -> Duration {
        self.heartbeat_tracker.current_interval()
    }

    /// Returns the shared [`SmartHeartbeatTracker`].
    #[must_use]
    pub fn smart_heartbeat_tracker(&self) -> Arc<SmartHeartbeatTracker> {
        Arc::clone(&self.heartbeat_tracker)
    }

    /// Updates app Foreground/Background lifecycle state (`US-024`, `US-045`).
    pub async fn set_lifecycle_state(&self, state: WsLifecycleState, has_active_call: bool) {
        let _ = self
            .outbound_tx
            .send(QuicOutboundCmd::SetLifecycle {
                state,
                has_active_call,
            })
            .await;
    }

    /// Notifies the active QUIC loop of a network profile switch (`30s` safe Mars reset).
    pub async fn on_network_profile_changed(&self, profile_key: impl Into<String>) {
        let _ = self
            .outbound_tx
            .send(QuicOutboundCmd::NetworkProfileChanged {
                profile_key: profile_key.into(),
            })
            .await;
    }

    /// Sends an application-level `Ping` frame and awaits the correlated `Pong`.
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
                "unexpected QUIC reply payload for Ping",
            )),
        }
    }

    /// Returns `true` once the background QUIC I/O loop has exited.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.outbound_tx.is_closed()
    }

    /// Requests clean closure of the QUIC stream and connection.
    pub async fn close(&self) {
        let _ = self.outbound_tx.send(QuicOutboundCmd::Close).await;
    }

    fn insert_pending(
        &self,
        corr_id: u64,
        tx: oneshot::Sender<Result<proto::WirePayload, TransportError>>,
    ) -> Result<(), TransportError> {
        let mut guard = self.pending.lock().map_err(|_| {
            TransportError::new(CoreErrorCode::Internal, "QUIC pending map lock poisoned")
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
impl WsTransport for QuicClientHandle {
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        let _ = self.replay_guard.enforce(&payload)?;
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
            .send(QuicOutboundCmd::Frame(wire_bytes))
            .await
            .is_err()
        {
            self.remove_pending(corr_id);
            return Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "QUIC outbound channel closed",
            ));
        }

        match timeout(self.request_timeout, reply_rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "QUIC disconnected while awaiting response",
            )),
            Err(_) => {
                self.remove_pending(corr_id);
                Err(TransportError::new(
                    CoreErrorCode::ServiceUnavailable,
                    format!("QUIC request {corr_id} timed out"),
                ))
            }
        }
    }

    async fn send_fire_and_forget(
        &self,
        payload: proto::WirePayload,
    ) -> Result<(), TransportError> {
        let _ = self.replay_guard.enforce(&payload)?;
        let wire_bytes = encode_envelope_async(
            0,
            Utc::now().timestamp_millis(),
            payload,
            self.supports_zstd,
        )
        .await?;
        self.outbound_tx
            .send(QuicOutboundCmd::Frame(wire_bytes))
            .await
            .map_err(|_| {
                TransportError::new(
                    CoreErrorCode::ServiceUnavailable,
                    "QUIC outbound channel closed",
                )
            })
    }
}

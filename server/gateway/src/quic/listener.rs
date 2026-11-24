//! `quinn` QUIC UDP listener & [`WsFrameTransport`] adapter with 0-RTT anti-replay (`US-045`).

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use async_trait::async_trait;
use metrics::{counter, gauge};
use tokio::sync::watch;
use tracing::{debug, info, warn};

use chat_common::config::QuicConfig;
use chat_common::error::AppError;

use crate::ws::session::{WsFrameTransport, WsSessionDeps, WsStreamFrame, serve_websocket_session};

use super::framing::{read_framed_envelope, verify_zero_rtt_frame_safe, write_framed_envelope};
use super::tls::build_quic_server_config;

/// `OpenMetrics` gauge tracking live QUIC connections (`api-design.md` §4.2).
pub const METRIC_QUIC_ACTIVE_CONNECTIONS: &str = "quic_active_connections";
/// `OpenMetrics` counter tracking QUIC-to-WSS fallback events (`api-design.md` §4.2).
pub const METRIC_QUIC_WSS_FALLBACK_TOTAL: &str = "quic_wss_fallback_total";

/// Adapts a bidirectional `quinn` stream (`u32 BE + WireEnvelope`) to [`WsFrameTransport`] so QUIC
/// sessions share 100% of the gateway `ClientHello` / JWT / `WsHub` / dispatcher pipeline.
pub struct QuicFrameTransport {
    send: quinn::SendStream,
    recv: quinn::RecvStream,
    connection: quinn::Connection,
    handshake_confirmed: Arc<AtomicBool>,
}

impl fmt::Debug for QuicFrameTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuicFrameTransport")
            .field(
                "handshake_confirmed",
                &self.handshake_confirmed.load(Ordering::Relaxed),
            )
            .finish_non_exhaustive()
    }
}

impl QuicFrameTransport {
    #[must_use]
    pub const fn new(
        send: quinn::SendStream,
        recv: quinn::RecvStream,
        connection: quinn::Connection,
        handshake_confirmed: Arc<AtomicBool>,
    ) -> Self {
        Self {
            send,
            recv,
            connection,
            handshake_confirmed,
        }
    }
}

#[async_trait]
impl WsFrameTransport for QuicFrameTransport {
    async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>> {
        let raw = match read_framed_envelope(&mut self.recv).await? {
            Ok(bytes) => bytes,
            Err(err) => return Some(Err(err)),
        };

        if !self.handshake_confirmed.load(Ordering::Acquire)
            && let Err(err) = verify_zero_rtt_frame_safe(raw.clone()).await
        {
            warn!(
                service = "gateway",
                error_code = err.error_code().as_str(),
                "rejected non-idempotent frame on unconfirmed QUIC 0-RTT connection"
            );
            counter!("quic_zero_rtt_replay_rejected_total").increment(1);
            return Some(Err(err.client_message()));
        }

        Some(Ok(WsStreamFrame::Binary(raw)))
    }

    async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String> {
        match frame {
            WsStreamFrame::Binary(bytes) => write_framed_envelope(&mut self.send, &bytes).await,
            WsStreamFrame::Close { code, reason } => {
                let _ = self.send.finish();
                self.connection
                    .close(quinn::VarInt::from_u32(u32::from(code)), reason.as_bytes());
                Ok(())
            }
            WsStreamFrame::Ping(_) | WsStreamFrame::Pong(_) | WsStreamFrame::Text => Ok(()),
        }
    }
}

/// Bound `quinn` QUIC UDP listener serving `chat-v1-quic` bidirectional sessions.
pub struct QuicListener {
    endpoint: quinn::Endpoint,
    local_addr: SocketAddr,
    cert_der: Vec<u8>,
    session_deps: Arc<WsSessionDeps>,
    active_connections: Arc<AtomicUsize>,
}

impl fmt::Debug for QuicListener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuicListener")
            .field("local_addr", &self.local_addr)
            .field(
                "active_connections",
                &self.active_connections.load(Ordering::Relaxed),
            )
            .finish_non_exhaustive()
    }
}

impl QuicListener {
    /// Binds the UDP socket and initializes `rustls` (`ring` provider) + `quinn` server config.
    pub fn bind(cfg: &QuicConfig, session_deps: Arc<WsSessionDeps>) -> Result<Self, AppError> {
        Self::bind_with_counter(cfg, session_deps, Arc::new(AtomicUsize::new(0)))
    }

    /// Binds the UDP socket sharing an external `active_connections` counter for admin stats.
    pub fn bind_with_counter(
        cfg: &QuicConfig,
        session_deps: Arc<WsSessionDeps>,
        active_connections: Arc<AtomicUsize>,
    ) -> Result<Self, AppError> {
        let bind_addr: SocketAddr =
            cfg.listen_addr
                .parse()
                .map_err(|_| AppError::InvalidInput {
                    message: format!("invalid QUIC_LISTEN_ADDR '{}'", cfg.listen_addr),
                })?;
        let (server_cfg, cert_der) = build_quic_server_config(cfg)?;
        let endpoint = quinn::Endpoint::server(server_cfg, bind_addr)
            .map_err(|err| AppError::Internal(Box::new(err)))?;
        let local_addr = endpoint
            .local_addr()
            .map_err(|err| AppError::Internal(Box::new(err)))?;

        info!(
            service = "gateway",
            quic_addr = %local_addr,
            alpn = %cfg.alpn_protocol,
            idle_timeout_secs = cfg.idle_timeout_secs,
            "bound QUIC UDP listener"
        );

        Ok(Self {
            endpoint,
            local_addr,
            cert_der,
            session_deps,
            active_connections,
        })
    }

    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    #[must_use]
    pub fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }

    #[must_use]
    pub fn active_connections_handle(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.active_connections)
    }

    /// Spawns the background QUIC accept loop; stops cleanly on `drain_rx`.
    #[must_use]
    pub fn spawn(self, mut drain_rx: watch::Receiver<bool>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    changed = drain_rx.changed() => {
                        if changed.is_err() || *drain_rx.borrow() {
                            break;
                        }
                    }
                    maybe_incoming = self.endpoint.accept() => {
                        let Some(incoming) = maybe_incoming else {
                            break;
                        };
                        let deps = Arc::clone(&self.session_deps);
                        let active = Arc::clone(&self.active_connections);
                        tokio::spawn(async move {
                            handle_incoming_quic(incoming, deps, active).await;
                        });
                    }
                }
            }
            self.endpoint
                .close(quinn::VarInt::from_u32(1001), b"server draining");
            debug!(service = "gateway", "QUIC UDP listener stopped");
        })
    }
}

async fn handle_incoming_quic(
    incoming: quinn::Incoming,
    deps: Arc<WsSessionDeps>,
    active_connections: Arc<AtomicUsize>,
) {
    let Some((connection, handshake_confirmed)) = accept_quic_connection(incoming).await else {
        return;
    };
    let _guard = ActiveQuicConnGuard::enter(active_connections);
    let Ok((send, recv)) = connection.accept_bi().await else {
        return;
    };
    let mut transport = QuicFrameTransport::new(send, recv, connection, handshake_confirmed);
    serve_websocket_session(&mut transport, deps).await;
}

async fn accept_quic_connection(
    incoming: quinn::Incoming,
) -> Option<(quinn::Connection, Arc<AtomicBool>)> {
    let connecting = incoming.accept().ok()?;
    match connecting.into_0rtt() {
        Ok((conn, zero_rtt_accepted)) => {
            let confirmed = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&confirmed);
            tokio::spawn(async move {
                zero_rtt_accepted.await;
                flag.store(true, Ordering::Release);
            });
            Some((conn, confirmed))
        }
        Err(retry_connecting) => retry_connecting
            .await
            .ok()
            .map(|conn| (conn, Arc::new(AtomicBool::new(true)))),
    }
}

struct ActiveQuicConnGuard {
    counter: Arc<AtomicUsize>,
}

impl ActiveQuicConnGuard {
    #[allow(clippy::cast_precision_loss)]
    fn enter(counter: Arc<AtomicUsize>) -> Self {
        let now = counter.fetch_add(1, Ordering::AcqRel).saturating_add(1);
        gauge!(METRIC_QUIC_ACTIVE_CONNECTIONS).set(now as f64);
        Self { counter }
    }
}

impl Drop for ActiveQuicConnGuard {
    #[allow(clippy::cast_precision_loss)]
    fn drop(&mut self) {
        let now = self
            .counter
            .fetch_sub(1, Ordering::AcqRel)
            .saturating_sub(1);
        gauge!(METRIC_QUIC_ACTIVE_CONNECTIONS).set(now as f64);
    }
}

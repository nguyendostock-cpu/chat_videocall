//! QUIC-first [`TransportConnector`] with bounded `<= 2.000 ms` automatic WSS fallback (`US-045`)
//! and unified [`ActiveTransportHandle`] implementing [`WsTransport`].

use std::time::Duration;

use async_trait::async_trait;
use chat_proto::v1 as proto;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};
use tracing::{info, warn};

use crate::transport::ws_client::{
    WsClientConfig, WsClientHandle, WsLifecycleState, WsPushEvent, WsTransport,
};
use crate::transport::{CoreErrorCode, TransportError};

use super::config::QuicClientConfig;
use super::connection::QuicClientHandle;
use super::fallback_policy::{FallbackRacePolicy, TransportConnectDiagnostics, TransportMode};

/// Unified transport handle delegating seamlessly to QUIC or WSS (`WsTransport`-compatible).
#[derive(Debug, Clone)]
pub struct ActiveTransportHandle {
    inner: TransportHandleInner,
    mode: TransportMode,
}

#[derive(Debug, Clone)]
enum TransportHandleInner {
    Quic(QuicClientHandle),
    Wss(WsClientHandle),
}

impl ActiveTransportHandle {
    /// Returns the active transport mode (`QUIC`, `WSS_FALLBACK`, or `WSS_ONLY`).
    #[must_use]
    pub const fn mode(&self) -> TransportMode {
        self.mode
    }

    /// Returns the `ServerHello` negotiated on the winning transport.
    #[must_use]
    pub const fn server_hello(&self) -> &proto::ServerHello {
        match &self.inner {
            TransportHandleInner::Quic(h) => h.server_hello(),
            TransportHandleInner::Wss(h) => h.server_hello(),
        }
    }

    /// Returns the active heartbeat interval for diagnostics.
    #[must_use]
    pub fn current_heartbeat_interval(&self) -> Duration {
        match &self.inner {
            TransportHandleInner::Quic(h) => h.current_heartbeat_interval(),
            TransportHandleInner::Wss(h) => h.current_heartbeat_interval(),
        }
    }

    /// Propagates Foreground/Background lifecycle state to the active transport loop.
    pub async fn set_lifecycle_state(&self, state: WsLifecycleState, has_active_call: bool) {
        match &self.inner {
            TransportHandleInner::Quic(h) => h.set_lifecycle_state(state, has_active_call).await,
            TransportHandleInner::Wss(h) => h.set_lifecycle_state(state, has_active_call).await,
        }
    }

    /// Sends an application `Ping` frame and awaits `Pong`.
    pub async fn send_ping(&self, seq: u64) -> Result<proto::Pong, TransportError> {
        match &self.inner {
            TransportHandleInner::Quic(h) => h.send_ping(seq).await,
            TransportHandleInner::Wss(h) => h.send_ping(seq).await,
        }
    }

    /// Returns `true` once the active transport I/O loop has exited.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        match &self.inner {
            TransportHandleInner::Quic(h) => h.is_closed(),
            TransportHandleInner::Wss(h) => h.is_closed(),
        }
    }

    /// Gracefully closes the active transport session.
    pub async fn close(&self) {
        match &self.inner {
            TransportHandleInner::Quic(h) => h.close().await,
            TransportHandleInner::Wss(h) => h.close().await,
        }
    }
}

#[async_trait]
impl WsTransport for ActiveTransportHandle {
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        match &self.inner {
            TransportHandleInner::Quic(h) => h.send_request(payload).await,
            TransportHandleInner::Wss(h) => h.send_request(payload).await,
        }
    }

    async fn send_fire_and_forget(
        &self,
        payload: proto::WirePayload,
    ) -> Result<(), TransportError> {
        match &self.inner {
            TransportHandleInner::Quic(h) => h.send_fire_and_forget(payload).await,
            TransportHandleInner::Wss(h) => h.send_fire_and_forget(payload).await,
        }
    }
}

/// Result returned by [`TransportConnector::connect`].
#[derive(Debug)]
pub struct TransportConnectOutcome {
    pub handle: ActiveTransportHandle,
    pub push_rx: mpsc::Receiver<WsPushEvent>,
    pub diagnostics: TransportConnectDiagnostics,
}

/// Orchestrates QUIC-first connection with bounded `<= 2.000 ms` automatic WSS fallback (`US-045`).
#[derive(Debug, Clone, Copy)]
pub struct TransportConnector {
    policy: FallbackRacePolicy,
}

impl Default for TransportConnector {
    fn default() -> Self {
        Self::new(FallbackRacePolicy::default())
    }
}

impl TransportConnector {
    /// Creates a connector with a normalized `<= 2.000 ms` fallback policy.
    #[must_use]
    pub fn new(policy: FallbackRacePolicy) -> Self {
        Self {
            policy: policy.normalized(),
        }
    }

    /// Connects using QUIC when configured, racing/falling back to WSS/TLS 1.3 within `<= 2.000 ms`
    /// if UDP is blocked or QUIC handshake stalls.
    pub async fn connect(
        &self,
        quic_config: Option<QuicClientConfig>,
        ws_config: WsClientConfig,
    ) -> Result<TransportConnectOutcome, TransportError> {
        let Some(mut quic_cfg) = quic_config else {
            return connect_wss_only(ws_config).await;
        };

        let total_budget = Duration::from_millis(self.policy.total_deadline_ms);
        let head_start = Duration::from_millis(self.policy.quic_head_start_ms);
        quic_cfg.connect_timeout = quic_cfg.connect_timeout.min(total_budget);

        let started = Instant::now();
        let mut quic_task = tokio::spawn(QuicClientHandle::connect(quic_cfg));

        let quic_early_err = tokio::select! {
            res = &mut quic_task => match flatten_join(res) {
                Ok((quic_handle, push_rx)) => return Ok(build_quic_outcome(quic_handle, push_rx)),
                Err(err) => Some(err),
            },
            () = sleep(head_start) => None,
        };

        let remaining = total_budget.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            quic_task.abort();
            return Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "QUIC connect exceeded 2000ms fallback budget",
            ));
        }

        let mut bounded_ws_cfg = ws_config;
        bounded_ws_cfg.handshake_timeout = bounded_ws_cfg.handshake_timeout.min(remaining);
        if let Some(quic_err) = quic_early_err {
            return connect_wss_fallback(bounded_ws_cfg, started, remaining, quic_err.to_string())
                .await;
        }
        run_parallel_race(quic_task, bounded_ws_cfg, started, remaining).await
    }
}

async fn connect_wss_only(
    ws_config: WsClientConfig,
) -> Result<TransportConnectOutcome, TransportError> {
    let (ws_handle, push_rx) = WsClientHandle::connect(ws_config).await?;
    Ok(TransportConnectOutcome {
        handle: ActiveTransportHandle {
            inner: TransportHandleInner::Wss(ws_handle),
            mode: TransportMode::WssOnly,
        },
        push_rx,
        diagnostics: TransportConnectDiagnostics {
            mode: TransportMode::WssOnly,
            quic_fallback_ms: None,
            used_zero_rtt: false,
            fallback_reason: None,
        },
    })
}

async fn run_parallel_race(
    mut quic_task: tokio::task::JoinHandle<
        Result<(QuicClientHandle, mpsc::Receiver<WsPushEvent>), TransportError>,
    >,
    bounded_ws_cfg: WsClientConfig,
    started: Instant,
    remaining: Duration,
) -> Result<TransportConnectOutcome, TransportError> {
    let mut ws_task = tokio::spawn(WsClientHandle::connect(bounded_ws_cfg));
    match timeout(
        remaining,
        race_quic_and_wss(&mut quic_task, &mut ws_task, started),
    )
    .await
    {
        Ok(Ok(outcome)) => Ok(outcome),
        Ok(Err(err)) => {
            quic_task.abort();
            ws_task.abort();
            Err(err)
        }
        Err(_) => {
            quic_task.abort();
            ws_task.abort();
            Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "both QUIC and WSS fallback exceeded 2000ms budget",
            ))
        }
    }
}

async fn race_quic_and_wss(
    quic_task: &mut tokio::task::JoinHandle<
        Result<(QuicClientHandle, mpsc::Receiver<WsPushEvent>), TransportError>,
    >,
    ws_task: &mut tokio::task::JoinHandle<
        Result<(WsClientHandle, mpsc::Receiver<WsPushEvent>), TransportError>,
    >,
    started: Instant,
) -> Result<TransportConnectOutcome, TransportError> {
    tokio::select! {
        q_res = &mut *quic_task => match flatten_join(q_res) {
            Ok((quic_handle, push_rx)) => {
                ws_task.abort();
                Ok(build_quic_outcome(quic_handle, push_rx))
            }
            Err(quic_err) => {
                let (ws_handle, push_rx) = flatten_join(ws_task.await)?;
                Ok(build_wss_fallback_outcome(ws_handle, push_rx, started, quic_err.to_string()))
            }
        },
        w_res = &mut *ws_task => match flatten_join(w_res) {
            Ok((ws_handle, push_rx)) => {
                quic_task.abort();
                Ok(build_wss_fallback_outcome(
                    ws_handle,
                    push_rx,
                    started,
                    "QUIC handshake stalled/UDP blackholed".to_owned(),
                ))
            }
            Err(ws_err) => {
                let (quic_handle, push_rx) = flatten_join(quic_task.await).map_err(|_| ws_err)?;
                Ok(build_quic_outcome(quic_handle, push_rx))
            }
        },
    }
}

async fn connect_wss_fallback(
    ws_cfg: WsClientConfig,
    started: Instant,
    remaining: Duration,
    reason: String,
) -> Result<TransportConnectOutcome, TransportError> {
    let (ws_handle, push_rx) = timeout(remaining, WsClientHandle::connect(ws_cfg))
        .await
        .map_err(|_| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "WSS fallback connect timed out within 2000ms budget",
            )
        })??;
    Ok(build_wss_fallback_outcome(
        ws_handle, push_rx, started, reason,
    ))
}

fn build_quic_outcome(
    quic_handle: QuicClientHandle,
    push_rx: mpsc::Receiver<WsPushEvent>,
) -> TransportConnectOutcome {
    let used_zero_rtt = quic_handle.used_zero_rtt();
    info!(
        target: "core_sdk::transport::quic_client",
        used_zero_rtt,
        "selected QUIC primary transport"
    );
    TransportConnectOutcome {
        handle: ActiveTransportHandle {
            inner: TransportHandleInner::Quic(quic_handle),
            mode: TransportMode::Quic,
        },
        push_rx,
        diagnostics: TransportConnectDiagnostics {
            mode: TransportMode::Quic,
            quic_fallback_ms: None,
            used_zero_rtt,
            fallback_reason: None,
        },
    }
}

fn build_wss_fallback_outcome(
    ws_handle: WsClientHandle,
    push_rx: mpsc::Receiver<WsPushEvent>,
    started: Instant,
    reason: String,
) -> TransportConnectOutcome {
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    warn!(
        target: "core_sdk::transport::quic_client",
        quic_fallback_ms = elapsed_ms,
        fallback_reason = %reason,
        "QUIC fell back to WSS/TLS 1.3"
    );
    TransportConnectOutcome {
        handle: ActiveTransportHandle {
            inner: TransportHandleInner::Wss(ws_handle),
            mode: TransportMode::WssFallback,
        },
        push_rx,
        diagnostics: TransportConnectDiagnostics {
            mode: TransportMode::WssFallback,
            quic_fallback_ms: Some(elapsed_ms),
            used_zero_rtt: false,
            fallback_reason: Some(reason),
        },
    }
}

fn flatten_join<T>(
    joined: Result<Result<T, TransportError>, tokio::task::JoinError>,
) -> Result<T, TransportError> {
    joined.map_err(|err| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            format!("transport connect task aborted: {err}"),
        )
    })?
}

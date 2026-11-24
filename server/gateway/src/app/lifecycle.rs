//! Server lifecycle: DB migrations, background workers, dual listeners & Graceful Shutdown (`WP-09`).

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use chat_common::error::AppError;
use chat_sync_engine::broker::BrokerTopic;
use chat_sync_engine::ttl_gc::{PgTtlGcStore, TtlGcRunner};

use crate::admin_socket::{serve_admin_socket, spawn_sighup_reloader};
use crate::middleware::rate_limit::DEFAULT_CLEANUP_INTERVAL;
use crate::middleware::spawn_rate_limit_cleanup;
use crate::signaling::{CallSignalingManager, DEFAULT_TIMEOUT_SWEEP_INTERVAL};
use crate::state::{AppState, GatewayConfig};
use crate::ws::ShutdownSummary;

use super::phase4_lifecycle::start_phase4_workers;
use super::router::{build_http_router, build_metrics_router};

/// Runs embedded `server/migrations/*.sql` idempotently against `pool`.
pub async fn run_migrations(pool: &PgPool) -> Result<(), AppError> {
    sqlx::migrate!("../migrations")
        .run(pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
}

/// Initializes structured Zero-PII JSON logging (`tracing-subscriber`, `US-036`).
pub fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn,tower_http=info"));
    let _ = tracing_subscriber::fmt()
        .json()
        .with_env_filter(filter)
        .with_current_span(false)
        .try_init();
}

/// Awaits OS termination signal (`SIGINT` or Unix `SIGTERM`) for Graceful Shutdown (`US-040`).
pub async fn wait_for_shutdown_signal() -> &'static str {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => "SIGINT",
                    _ = sigterm.recv() => "SIGTERM",
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
                "SIGINT"
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        "SIGINT"
    }
}

/// Running `chat-gateway` instance owning HTTP/WS, QUIC UDP, loopback `/metrics`, admin socket, and workers.
pub struct RunningGateway {
    pub state: AppState,
    pub http_addr: SocketAddr,
    pub metrics_addr: SocketAddr,
    pub quic_addr: Option<SocketAddr>,
    pub quic_cert_der: Option<Vec<u8>>,
    graceful_shutdown_timeout: Duration,
    http_shutdown_tx: watch::Sender<bool>,
    http_handle: JoinHandle<()>,
    metrics_handle: JoinHandle<()>,
    worker_handles: Vec<JoinHandle<()>>,
}

impl fmt::Debug for RunningGateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunningGateway")
            .field("http_addr", &self.http_addr)
            .field("metrics_addr", &self.metrics_addr)
            .field("quic_addr", &self.quic_addr)
            .field("worker_count", &self.worker_handles.len())
            .finish_non_exhaustive()
    }
}

impl RunningGateway {
    /// Starts public HTTP/WS listener, optional QUIC UDP listener, loopback `/metrics` listener,
    /// optional local admin socket, and all background maintenance workers.
    pub async fn start(
        state: AppState,
        cfg: &GatewayConfig,
        http_listener: TcpListener,
        metrics_listener: TcpListener,
        enable_admin_listener: bool,
        run_startup_ttl_gc: bool,
    ) -> Result<Self, AppError> {
        let http_addr = http_listener
            .local_addr()
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        let metrics_addr = metrics_listener
            .local_addr()
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        run_optional_startup_gc(&state, run_startup_ttl_gc).await;
        let mut worker_handles = spawn_background_workers(&state, cfg, enable_admin_listener).await;
        let drain_rx = state.ws_hub.subscribe_drain();
        let quic_info = start_phase4_workers(&state, cfg, &drain_rx, &mut worker_handles)?;

        let (http_shutdown_tx, http_shutdown_rx) = watch::channel(false);
        let http_handle = spawn_http_server(
            http_listener,
            build_http_router(state.clone()),
            http_shutdown_rx.clone(),
        );
        let metrics_handle = spawn_metrics_server(
            metrics_listener,
            build_metrics_router(state.clone()),
            http_shutdown_rx,
        );

        let (quic_addr, quic_cert_der) = match quic_info {
            Some(q) => (Some(q.local_addr), Some(q.cert_der)),
            None => (None, None),
        };
        info!(
            service = "gateway",
            http_addr = %http_addr,
            metrics_addr = %metrics_addr,
            quic_addr = ?quic_addr,
            "chat-gateway listeners started"
        );

        Ok(Self {
            state,
            http_addr,
            metrics_addr,
            quic_addr,
            quic_cert_der,
            graceful_shutdown_timeout: cfg.graceful_shutdown_timeout,
            http_shutdown_tx,
            http_handle,
            metrics_handle,
            worker_handles,
        })
    }

    /// Executes Graceful Shutdown (`US-040`): drains WS sessions (`ServerDraining` + in-flight
    /// convergence), stops HTTP/QUIC/metrics/admin listeners, `ClusterBroker`, and closes `PgPool`.
    pub async fn shutdown(self, reason: &str) -> ShutdownSummary {
        let summary = self
            .state
            .ws_hub
            .graceful_shutdown(reason, self.graceful_shutdown_timeout)
            .await;

        let _ = self.http_shutdown_tx.send(true);
        await_shutdown_task(self.http_handle, Duration::from_secs(5), "http_listener").await;
        await_shutdown_task(
            self.metrics_handle,
            Duration::from_secs(5),
            "metrics_listener",
        )
        .await;

        for handle in self.worker_handles {
            await_shutdown_task(handle, Duration::from_secs(2), "background_worker").await;
        }
        if let Some(ref cluster_broker) = self.state.cluster_broker {
            cluster_broker.shutdown();
        }
        self.state.pool.close().await;
        info!(
            service = "gateway",
            reason,
            notified_ws = summary.drain_report.notified_connections,
            in_flight_drained = summary.in_flight_drained,
            force_closed = summary.force_closed_connections,
            "chat-gateway graceful shutdown complete"
        );
        summary
    }
}

async fn await_shutdown_task(handle: JoinHandle<()>, timeout: Duration, component: &'static str) {
    if tokio::time::timeout(timeout, handle).await.is_err() {
        warn!(
            service = "gateway",
            component, "timed out waiting for task shutdown"
        );
    }
}

async fn run_optional_startup_gc(state: &AppState, run_startup_ttl_gc: bool) {
    if !run_startup_ttl_gc {
        return;
    }
    if let Err(err) = state.ttl_gc.run_cycle().await {
        warn!(
            service = "gateway",
            error_code = err.error_code().as_str(),
            "startup TTL GC partition check encountered an error"
        );
    }
}

const DEFAULT_SFU_REAP_INTERVAL: Duration = Duration::from_secs(15);

async fn spawn_background_workers(
    state: &AppState,
    cfg: &GatewayConfig,
    enable_admin_listener: bool,
) -> Vec<JoinHandle<()>> {
    let drain_rx = state.ws_hub.subscribe_drain();
    let mut handles = vec![
        state
            .ws_hub
            .spawn_session_revocation_listener(Arc::clone(&state.broker)),
        spawn_rate_limit_cleanup(
            Arc::clone(&state.rate_limiter),
            drain_rx.clone(),
            DEFAULT_CLEANUP_INTERVAL,
        ),
        spawn_ttl_gc_worker(
            Arc::clone(&state.ttl_gc),
            drain_rx.clone(),
            cfg.ttl_gc_interval,
        ),
        state
            .call_signaling
            .spawn_timeout_sweeper(drain_rx.clone(), DEFAULT_TIMEOUT_SWEEP_INTERVAL),
        spawn_sighup_reloader(Arc::clone(&state.admin_socket), drain_rx.clone()),
    ];

    if cfg.sfu.enabled {
        handles.push(spawn_sfu_reaper_worker(
            Arc::clone(&state.call_signaling),
            drain_rx.clone(),
            DEFAULT_SFU_REAP_INTERVAL,
        ));
        match state
            .broker
            .subscribe(BrokerTopic::SessionRevocations)
            .await
        {
            Ok(sub) => handles.push(
                state
                    .call_signaling
                    .spawn_session_revocation_listener(sub, drain_rx.clone()),
            ),
            Err(err) => warn!(
                service = "gateway",
                error_code = err.error_code().as_str(),
                "failed to subscribe SFU session revocation listener"
            ),
        }
    }

    if enable_admin_listener {
        let admin_addr = cfg.admin_socket_addr.clone();
        let admin_state = Arc::clone(&state.admin_socket);
        handles.push(tokio::spawn(async move {
            if let Err(err) = serve_admin_socket(&admin_addr, admin_state, drain_rx).await {
                warn!(
                    service = "gateway",
                    error_code = err.error_code().as_str(),
                    "admin socket listener exited with error"
                );
            }
        }));
    }
    handles
}

fn spawn_http_server(
    listener: TcpListener,
    router: axum::Router,
    mut shutdown_rx: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        let server = axum::serve(listener, service).with_graceful_shutdown(async move {
            wait_for_flag(&mut shutdown_rx).await;
        });
        if let Err(err) = server.await {
            warn!(service = "gateway", error = %err, "public HTTP/WS server stopped with error");
        }
    })
}

fn spawn_metrics_server(
    listener: TcpListener,
    router: axum::Router,
    mut shutdown_rx: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let server = axum::serve(listener, router).with_graceful_shutdown(async move {
            wait_for_flag(&mut shutdown_rx).await;
        });
        if let Err(err) = server.await {
            warn!(service = "gateway", error = %err, "metrics HTTP server stopped with error");
        }
    })
}

fn spawn_ttl_gc_worker(
    ttl_gc: Arc<TtlGcRunner<PgTtlGcStore>>,
    mut drain_rx: watch::Receiver<bool>,
    interval: Duration,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;
        loop {
            tokio::select! {
                biased;
                changed = drain_rx.changed() => {
                    if changed.is_err() || *drain_rx.borrow() {
                        break;
                    }
                }
                _ = ticker.tick() => {
                    if let Err(err) = ttl_gc.run_cycle().await {
                        warn!(
                            service = "gateway",
                            error_code = err.error_code().as_str(),
                            "scheduled TTL GC cycle failed"
                        );
                    }
                }
            }
        }
    })
}

fn spawn_sfu_reaper_worker(
    call_signaling: Arc<CallSignalingManager>,
    mut drain_rx: watch::Receiver<bool>,
    interval: Duration,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;
        loop {
            tokio::select! {
                biased;
                changed = drain_rx.changed() => {
                    if changed.is_err() || *drain_rx.borrow() {
                        break;
                    }
                }
                _ = ticker.tick() => {
                    if let Err(err) = call_signaling.reap_empty_sfu_rooms().await {
                        warn!(
                            service = "gateway",
                            error_code = err.error_code().as_str(),
                            "scheduled SFU empty-room reaper cycle failed"
                        );
                    }
                }
            }
        }
    })
}

async fn wait_for_flag(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    while rx.changed().await.is_ok() {
        if *rx.borrow() {
            return;
        }
    }
}

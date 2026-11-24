//! Phase 4 lifecycle hooks: telemetry ingest worker and optional `quinn` QUIC UDP listener (`WP-37`).

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use chat_common::error::AppError;

use crate::modules::telemetry::{PgTelemetryRepository, spawn_telemetry_ingest_worker};
use crate::quic::QuicListener;
use crate::state::{AppState, GatewayConfig};

/// Bound QUIC UDP listener metadata exposed on [`super::RunningGateway`].
pub(super) struct StartedQuicInfo {
    pub(super) local_addr: SocketAddr,
    pub(super) cert_der: Vec<u8>,
}

/// Spawns the bounded telemetry ingest worker and optional QUIC UDP listener, appending their
/// join handles to `handles` for clean drain-triggered shutdown.
pub(super) fn start_phase4_workers(
    state: &AppState,
    cfg: &GatewayConfig,
    drain_rx: &watch::Receiver<bool>,
    handles: &mut Vec<JoinHandle<()>>,
) -> Result<Option<StartedQuicInfo>, AppError> {
    if let Some(rx) = state.take_telemetry_rx() {
        let repo = Arc::new(PgTelemetryRepository::new(state.pool.clone()));
        handles.push(spawn_telemetry_ingest_worker(rx, repo, drain_rx.clone()));
    }

    if !cfg.quic.enabled {
        return Ok(None);
    }

    let listener = QuicListener::bind_with_counter(
        &cfg.quic,
        Arc::clone(&state.ws_deps),
        Arc::clone(&state.quic_active_connections),
    )?;
    let info = StartedQuicInfo {
        local_addr: listener.local_addr(),
        cert_der: listener.cert_der().to_vec(),
    };
    handles.push(listener.spawn(drain_rx.clone()));
    Ok(Some(info))
}

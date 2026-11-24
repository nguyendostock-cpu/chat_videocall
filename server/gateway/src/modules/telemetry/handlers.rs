//! HTTP handler and bounded async ingest pipeline for `POST /api/v1/telemetry/client-events` (`US-043`).

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use metrics::counter;
use tokio::sync::{mpsc, watch};
use tracing::warn;

use chat_common::clock::Clock;
use chat_common::config::TelemetryConfig;
use chat_common::error::AppError;

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};

use super::domain::parse_and_validate_batch;
use super::repo::TelemetryRepository;
use super::types::{NormalizedTelemetryRow, TelemetryIngestResponse};

/// Shared state for the Zero-PII client telemetry ingestion module.
#[derive(Debug, Clone)]
pub struct TelemetryState {
    pub config: TelemetryConfig,
    pub ingest_tx: mpsc::Sender<Vec<NormalizedTelemetryRow>>,
    pub rate_limiter: Arc<RateLimitState>,
    pub clock: Arc<dyn Clock>,
}

/// Pair returned by [`TelemetryState::new`] so the gateway lifecycle spawns the background writer.
pub type TelemetryPipeline = (TelemetryState, mpsc::Receiver<Vec<NormalizedTelemetryRow>>);

impl TelemetryState {
    /// Creates [`TelemetryState`] and its bounded `mpsc` queue sized by `TelemetryConfig.queue_capacity`.
    #[must_use]
    pub fn new(
        config: TelemetryConfig,
        rate_limiter: Arc<RateLimitState>,
        clock: Arc<dyn Clock>,
    ) -> TelemetryPipeline {
        let capacity = config.queue_capacity.max(1);
        let (ingest_tx, ingest_rx) = mpsc::channel(capacity);
        (
            Self {
                config,
                ingest_tx,
                rate_limiter,
                clock,
            },
            ingest_rx,
        )
    }
}

/// `POST /api/v1/telemetry/client-events` — validates and enqueues Zero-PII client metrics (`202 Accepted`).
pub async fn ingest_client_events(
    State(state): State<TelemetryState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    body: Bytes,
) -> Result<impl IntoResponse, HttpError> {
    if !state.config.enabled {
        return Err(HttpError::with_request_id(AppError::Forbidden, req_id.0));
    }
    state
        .rate_limiter
        .check_device(RateLimitBucket::TelemetryDevice, principal.device_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let (rows, fallback_hits) = parse_and_validate_batch(&body, state.clock.now_utc())
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;
    let batch_len = u32::try_from(rows.len()).unwrap_or(u32::MAX);

    if fallback_hits > 0 {
        counter!("quic_wss_fallback_total").increment(fallback_hits);
    }

    if let Ok(()) = state.ingest_tx.try_send(rows) {
        counter!("telemetry_events_accepted_total").increment(u64::from(batch_len));
        Ok((
            StatusCode::ACCEPTED,
            Json(TelemetryIngestResponse {
                accepted_count: batch_len,
                dropped_count: 0,
            }),
        ))
    } else {
        counter!("telemetry_events_dropped_total").increment(u64::from(batch_len));
        Ok((
            StatusCode::ACCEPTED,
            Json(TelemetryIngestResponse {
                accepted_count: 0,
                dropped_count: batch_len,
            }),
        ))
    }
}

/// Spawns the background bounded-queue writer that flushes anonymous telemetry batches to storage.
#[must_use]
pub fn spawn_telemetry_ingest_worker(
    mut rx: mpsc::Receiver<Vec<NormalizedTelemetryRow>>,
    repo: Arc<dyn TelemetryRepository>,
    mut drain_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                changed = drain_rx.changed() => {
                    if changed.is_err() || *drain_rx.borrow() {
                        drain_remaining_batches(&mut rx, repo.as_ref()).await;
                        break;
                    }
                }
                maybe_batch = rx.recv() => {
                    let Some(batch) = maybe_batch else {
                        break;
                    };
                    flush_batch(repo.as_ref(), &batch).await;
                }
            }
        }
    })
}

async fn drain_remaining_batches(
    rx: &mut mpsc::Receiver<Vec<NormalizedTelemetryRow>>,
    repo: &dyn TelemetryRepository,
) {
    while let Ok(batch) = rx.try_recv() {
        flush_batch(repo, &batch).await;
    }
}

async fn flush_batch(repo: &dyn TelemetryRepository, batch: &[NormalizedTelemetryRow]) {
    if let Err(err) = repo.insert_batch(batch).await {
        warn!(
            service = "gateway",
            batch_size = batch.len(),
            error_code = err.error_code().as_str(),
            "failed to persist anonymous telemetry batch"
        );
    }
}

//! Zero-PII Remote Client Telemetry Vertical Slice (`US-043`, `WP-37`).
//!
//! Mounts `POST /api/v1/telemetry/client-events` behind JWT authentication, device GCRA
//! rate limiting (`<= 12/min/device`), strict `deny_unknown_fields` validation, and a bounded
//! background writer persisting zero PII to `telemetry_client_events`.

mod domain;
mod handlers;
mod repo;
mod types;

use axum::Router;
use axum::extract::FromRef;
use axum::routing::post;

use crate::middleware::auth_jwt::AuthJwtState;

pub use domain::{parse_and_validate_batch, validate_and_normalize_batch};
pub use handlers::{
    TelemetryPipeline, TelemetryState, ingest_client_events, spawn_telemetry_ingest_worker,
};
pub use repo::{InMemoryTelemetryRepository, PgTelemetryRepository, TelemetryRepository};
pub use types::{
    MAX_REPORTED_HEARTBEAT_SECS, MAX_SAMPLE_RATE_BPS, MAX_TELEMETRY_BATCH_EVENTS,
    MIN_REPORTED_HEARTBEAT_SECS, MIN_SAMPLE_RATE_BPS, NormalizedTelemetryRow,
    TELEMETRY_CLIENT_EVENTS_PATH, TELEMETRY_SCHEMA_VERSION, TelemetryBatchRequest,
    TelemetryEventDto, TelemetryEventKind, TelemetryIngestResponse, TelemetryPlatform,
    TelemetryTransportMode,
};

/// Mounts `POST /api/v1/telemetry/client-events` into the gateway `v1_router`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    TelemetryState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new().route(TELEMETRY_CLIENT_EVENTS_PATH, post(ingest_client_events))
}

#[cfg(test)]
mod tests;

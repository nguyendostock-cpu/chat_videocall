//! Phase 4 Opt-in Zero-PII Remote Client Telemetry collector (`US-043`, `ADR-010`).

pub mod collector;
pub mod schema;

pub use collector::{
    DEFAULT_TELEMETRY_QUEUE_CAPACITY, MAX_TELEMETRY_QUEUE_CAPACITY, TelemetryCollector,
    TelemetryCollectorConfig, TelemetryCollectorStatus,
};
pub use schema::{
    DEFAULT_SAMPLE_RATE_BPS, MAX_REPORTED_HEARTBEAT_SECS, MAX_SAMPLE_RATE_BPS,
    MIN_REPORTED_HEARTBEAT_SECS, MIN_SAMPLE_RATE_BPS, TelemetryBatchRequest, TelemetryEvent,
    TelemetryEventKind, TelemetryIngestResponse, TelemetryPlatform, TelemetryTransportMode,
    sanitize_app_version, sanitize_region_hint, validate_app_version, validate_region_hint,
};

/// Current client telemetry payload schema version (`api-design.md` §3.2 H).
pub const TELEMETRY_SCHEMA_VERSION: u32 = 1;

/// Maximum events allowed per telemetry upload batch (`api-design.md` §3.2 H).
pub const MAX_TELEMETRY_BATCH_EVENTS: usize = 50;

/// Remote client telemetry is strictly opt-in (`false` by default).
pub const DEFAULT_TELEMETRY_OPT_IN: bool = false;

#[cfg(test)]
mod tests;

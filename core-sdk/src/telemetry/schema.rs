//! Zero-PII Remote Client Telemetry wire schema & strict validators (`US-043`, `api-design.md` §3.2 H).
//!
//! By construction, every struct uses `#[serde(deny_unknown_fields)]` and omits all user, device,
//! conversation, network IP, email, and message content identifiers.

use serde::{Deserialize, Serialize};

use crate::telemetry::{MAX_TELEMETRY_BATCH_EVENTS, TELEMETRY_SCHEMA_VERSION};
use crate::transport::{CoreErrorCode, TransportError};

/// Minimum valid sampling rate in basis points (`0.01%`).
pub const MIN_SAMPLE_RATE_BPS: u32 = 1;
/// Maximum valid sampling rate in basis points (`100.00%`).
pub const MAX_SAMPLE_RATE_BPS: u32 = 10_000;
/// Default sampling rate in basis points (`10.00%`, `api-design.md` §4.2).
pub const DEFAULT_SAMPLE_RATE_BPS: u32 = 1_000;
/// Lower bound for reported smart heartbeat cadence in seconds (`telemetry_client_events` constraint).
pub const MIN_REPORTED_HEARTBEAT_SECS: u32 = 15;
/// Upper bound for reported smart heartbeat cadence in seconds (`telemetry_client_events` constraint).
pub const MAX_REPORTED_HEARTBEAT_SECS: u32 = 600;

const MAX_APP_VERSION_LEN: usize = 32;
const MAX_DURATION_METRIC_MS: u32 = 600_000;
const MAX_QUIC_FALLBACK_METRIC_MS: u32 = 60_000;

/// Client OS platform identifier matching `telemetry_client_events.platform`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TelemetryPlatform {
    Windows,
    Macos,
    Linux,
    Android,
    Ios,
}

/// Active transport mode matching `telemetry_client_events.transport_mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TelemetryTransportMode {
    Quic,
    WssFallback,
    WssOnly,
}

impl TelemetryTransportMode {
    /// Wire representation shared with `TransportDiagnosticsDto` and PG18 constraints.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quic => "QUIC",
            Self::WssFallback => "WSS_FALLBACK",
            Self::WssOnly => "WSS_ONLY",
        }
    }
}

/// Allowed anonymous quantitative telemetry event categories (`api-design.md` §3.2 H).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TelemetryEventKind {
    AppSessionSummary,
    ColdStart,
    SqliteHealth,
    TransportFallback,
    StorageEviction,
    E2eeDesyncRecovery,
}

/// Single strictly Zero-PII quantitative client telemetry event (`US-043`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryEvent {
    pub event_kind: TelemetryEventKind,
    pub recorded_at_ms: i64,
    #[serde(
        default,
        alias = "crash_free_session",
        skip_serializing_if = "Option::is_none"
    )]
    pub crash_free: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cold_start_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sqlite_busy_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wal_size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fts_p95_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quic_fallback_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart_heartbeat_secs: Option<u32>,
}

impl TelemetryEvent {
    /// Builds an anonymous session summary event recording `crash_free` status.
    #[must_use]
    pub const fn session_summary(recorded_at_ms: i64, crash_free_session: bool) -> Self {
        Self {
            event_kind: TelemetryEventKind::AppSessionSummary,
            recorded_at_ms,
            crash_free: Some(crash_free_session),
            cold_start_ms: None,
            sqlite_busy_count: None,
            wal_size_bytes: None,
            fts_p95_ms: None,
            quic_fallback_ms: None,
            smart_heartbeat_secs: None,
        }
    }

    /// Builds an anonymous cold-start latency event (`cold_start_ms`).
    #[must_use]
    pub const fn cold_start(recorded_at_ms: i64, cold_start_ms: u32) -> Self {
        Self {
            event_kind: TelemetryEventKind::ColdStart,
            recorded_at_ms,
            crash_free: None,
            cold_start_ms: Some(cold_start_ms),
            sqlite_busy_count: None,
            wal_size_bytes: None,
            fts_p95_ms: None,
            quic_fallback_ms: None,
            smart_heartbeat_secs: None,
        }
    }

    /// Builds an anonymous `SQLite` health snapshot (`sqlite_busy_count`, `wal_size_bytes`, `fts_p95_ms`).
    #[must_use]
    pub const fn sqlite_health(
        recorded_at_ms: i64,
        sqlite_busy_count: u32,
        wal_size_bytes: u64,
        fts_p95_ms: Option<u32>,
    ) -> Self {
        Self {
            event_kind: TelemetryEventKind::SqliteHealth,
            recorded_at_ms,
            crash_free: None,
            cold_start_ms: None,
            sqlite_busy_count: Some(sqlite_busy_count),
            wal_size_bytes: Some(wal_size_bytes),
            fts_p95_ms,
            quic_fallback_ms: None,
            smart_heartbeat_secs: None,
        }
    }

    /// Builds an anonymous QUIC-to-WSS fallback and smart heartbeat telemetry event.
    #[must_use]
    pub const fn transport_fallback(
        recorded_at_ms: i64,
        quic_fallback_ms: Option<u32>,
        smart_heartbeat_secs: Option<u32>,
    ) -> Self {
        Self {
            event_kind: TelemetryEventKind::TransportFallback,
            recorded_at_ms,
            crash_free: None,
            cold_start_ms: None,
            sqlite_busy_count: None,
            wal_size_bytes: None,
            fts_p95_ms: None,
            quic_fallback_ms,
            smart_heartbeat_secs,
        }
    }

    /// Builds an anonymous low-storage `< 50 MiB` LRU cache eviction event.
    #[must_use]
    pub const fn storage_eviction(recorded_at_ms: i64) -> Self {
        Self {
            event_kind: TelemetryEventKind::StorageEviction,
            recorded_at_ms,
            crash_free: None,
            cold_start_ms: None,
            sqlite_busy_count: None,
            wal_size_bytes: None,
            fts_p95_ms: None,
            quic_fallback_ms: None,
            smart_heartbeat_secs: None,
        }
    }

    /// Builds an anonymous E2EE session desync recovery counter event.
    #[must_use]
    pub const fn e2ee_desync_recovery(recorded_at_ms: i64) -> Self {
        Self {
            event_kind: TelemetryEventKind::E2eeDesyncRecovery,
            recorded_at_ms,
            crash_free: None,
            cold_start_ms: None,
            sqlite_busy_count: None,
            wal_size_bytes: None,
            fts_p95_ms: None,
            quic_fallback_ms: None,
            smart_heartbeat_secs: None,
        }
    }

    /// Validates numeric bounds against `telemetry_client_events` CHECK constraints.
    pub fn validate(&self) -> Result<(), TransportError> {
        if self.recorded_at_ms <= 0 {
            return Err(telemetry_invalid("recorded_at_ms must be positive"));
        }
        if let Some(ms) = self.cold_start_ms
            && ms > MAX_DURATION_METRIC_MS
        {
            return Err(telemetry_invalid("cold_start_ms exceeds upper bound"));
        }
        if let Some(ms) = self.fts_p95_ms
            && ms > MAX_DURATION_METRIC_MS
        {
            return Err(telemetry_invalid("fts_p95_ms exceeds upper bound"));
        }
        if let Some(ms) = self.quic_fallback_ms
            && ms > MAX_QUIC_FALLBACK_METRIC_MS
        {
            return Err(telemetry_invalid("quic_fallback_ms exceeds upper bound"));
        }
        if let Some(secs) = self.smart_heartbeat_secs
            && !(MIN_REPORTED_HEARTBEAT_SECS..=MAX_REPORTED_HEARTBEAT_SECS).contains(&secs)
        {
            return Err(telemetry_invalid(
                "smart_heartbeat_secs must be within 15..=600",
            ));
        }
        Ok(())
    }
}

/// Bounded Zero-PII telemetry upload batch sent to `POST /api/v1/telemetry/client-events`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryBatchRequest {
    pub schema_version: u32,
    pub sample_rate_bps: u32,
    pub platform: TelemetryPlatform,
    pub app_version: String,
    pub region_hint: String,
    pub transport_mode: TelemetryTransportMode,
    pub events: Vec<TelemetryEvent>,
}

impl TelemetryBatchRequest {
    /// Validates batch schema version, sampling bounds, Zero-PII metadata, and event limits.
    pub fn validate(&self) -> Result<(), TransportError> {
        if self.schema_version != TELEMETRY_SCHEMA_VERSION {
            return Err(telemetry_invalid("unsupported telemetry schema_version"));
        }
        if !(MIN_SAMPLE_RATE_BPS..=MAX_SAMPLE_RATE_BPS).contains(&self.sample_rate_bps) {
            return Err(telemetry_invalid(
                "sample_rate_bps must be within 1..=10000",
            ));
        }
        if self.events.is_empty() || self.events.len() > MAX_TELEMETRY_BATCH_EVENTS {
            return Err(telemetry_invalid(
                "telemetry batch must contain between 1 and 50 events",
            ));
        }
        validate_app_version(&self.app_version)?;
        validate_region_hint(&self.region_hint)?;
        for event in &self.events {
            event.validate()?;
        }
        Ok(())
    }
}

/// `202 Accepted` response payload returned by `POST /api/v1/telemetry/client-events`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryIngestResponse {
    pub accepted_count: u32,
    pub dropped_count: u32,
}

/// Validates an application version string strictly to prevent accidental PII injection.
pub fn validate_app_version(raw: &str) -> Result<(), TransportError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_APP_VERSION_LEN || trimmed != raw {
        return Err(telemetry_invalid("app_version must be 1..=32 ASCII chars"));
    }
    let valid_chars = trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'));
    if !valid_chars {
        return Err(telemetry_invalid(
            "app_version contains disallowed characters",
        ));
    }
    Ok(())
}

/// Validates a region hint (`"auto"` or `^[a-z0-9-]{2,32}$`).
pub fn validate_region_hint(raw: &str) -> Result<(), TransportError> {
    if raw == "auto" {
        return Ok(());
    }
    let len = raw.len();
    let valid_chars = raw
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !(2..=32).contains(&len) || !valid_chars {
        return Err(telemetry_invalid(
            "region_hint must be 'auto' or match ^[a-z0-9-]{2,32}$",
        ));
    }
    Ok(())
}

/// Sanitizes an arbitrary version string into a safe bounded telemetry label (fallback `"0.0.0"`).
#[must_use]
pub fn sanitize_app_version(raw: &str) -> String {
    let filtered: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        .take(MAX_APP_VERSION_LEN)
        .collect();
    if filtered.is_empty() {
        "0.0.0".to_owned()
    } else {
        filtered
    }
}

/// Sanitizes an optional region code into `"auto"` or a validated `^[a-z0-9-]{2,32}$` token.
#[must_use]
pub fn sanitize_region_hint(raw: Option<&str>) -> String {
    match raw.map(str::trim) {
        Some(candidate) if validate_region_hint(candidate).is_ok() => candidate.to_owned(),
        _ => "auto".to_owned(),
    }
}

fn telemetry_invalid(detail: &'static str) -> TransportError {
    TransportError::with_hint(
        CoreErrorCode::InvalidInput,
        "error.telemetry.invalid_schema",
        detail,
    )
    .with_retryable(false)
}

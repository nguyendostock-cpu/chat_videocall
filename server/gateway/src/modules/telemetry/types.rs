//! Zero-PII Remote Client Telemetry wire DTOs and normalized persistence rows (`US-043`, `WP-37`).
//!
//! Every wire struct uses `#[serde(deny_unknown_fields)]` and omits all PII/raw identifiers.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Current telemetry batch wire schema version (`api-design.md` §3.2 H).
pub const TELEMETRY_SCHEMA_VERSION: u32 = 1;
/// Hard ceiling of events per batch (`api-design.md` §3.2 H).
pub const MAX_TELEMETRY_BATCH_EVENTS: usize = 50;
/// Minimum sampling rate in basis points (`0.01%`).
pub const MIN_SAMPLE_RATE_BPS: u32 = 1;
/// Maximum sampling rate in basis points (`100.00%`).
pub const MAX_SAMPLE_RATE_BPS: u32 = 10_000;
/// Minimum reported smart heartbeat interval in seconds (`telemetry_client_events` CHECK).
pub const MIN_REPORTED_HEARTBEAT_SECS: u32 = 15;
/// Maximum reported smart heartbeat interval in seconds (`telemetry_client_events` CHECK).
pub const MAX_REPORTED_HEARTBEAT_SECS: u32 = 600;

/// Canonical Zero-PII client telemetry endpoint path (`api-design.md` §3.2 H).
pub const TELEMETRY_CLIENT_EVENTS_PATH: &str = "/api/v1/telemetry/client-events";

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

impl TelemetryPlatform {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "WINDOWS",
            Self::Macos => "MACOS",
            Self::Linux => "LINUX",
            Self::Android => "ANDROID",
            Self::Ios => "IOS",
        }
    }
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
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quic => "QUIC",
            Self::WssFallback => "WSS_FALLBACK",
            Self::WssOnly => "WSS_ONLY",
        }
    }
}

/// Allowed anonymous quantitative telemetry event kinds (`api-design.md` §3.2 H).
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

impl TelemetryEventKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AppSessionSummary => "APP_SESSION_SUMMARY",
            Self::ColdStart => "COLD_START",
            Self::SqliteHealth => "SQLITE_HEALTH",
            Self::TransportFallback => "TRANSPORT_FALLBACK",
            Self::StorageEviction => "STORAGE_EVICTION",
            Self::E2eeDesyncRecovery => "E2EE_DESYNC_RECOVERY",
        }
    }
}

/// Single strictly Zero-PII quantitative client telemetry event (`US-043`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryEventDto {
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

/// Bounded Zero-PII telemetry upload batch for `POST /api/v1/telemetry/client-events`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryBatchRequest {
    pub schema_version: u32,
    pub sample_rate_bps: u32,
    pub platform: TelemetryPlatform,
    pub app_version: String,
    pub region_hint: String,
    pub transport_mode: TelemetryTransportMode,
    pub events: Vec<TelemetryEventDto>,
}

/// `202 Accepted` response payload returned by `POST /api/v1/telemetry/client-events`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryIngestResponse {
    pub accepted_count: u32,
    pub dropped_count: u32,
}

/// Validated, strictly Zero-PII row persisted into `telemetry_client_events`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedTelemetryRow {
    pub recorded_at: DateTime<Utc>,
    pub event_kind: TelemetryEventKind,
    pub platform: TelemetryPlatform,
    pub app_version: String,
    pub region_hint: String,
    pub transport_mode: TelemetryTransportMode,
    pub sample_rate_bps: i32,
    pub crash_free: Option<bool>,
    pub cold_start_ms: Option<i32>,
    pub sqlite_busy_count: Option<i32>,
    pub wal_size_bytes: Option<i64>,
    pub fts_p95_ms: Option<i32>,
    pub quic_fallback_ms: Option<i32>,
    pub smart_heartbeat_secs: Option<i32>,
}

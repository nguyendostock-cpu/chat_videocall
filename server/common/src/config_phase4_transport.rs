//! Phase 4 `quinn` QUIC listener & decoupled Zero-PII Telemetry configurations (`WP-32`, `ADR-010`).

use crate::config::{optional_env, parse_bool_lookup, parse_lookup};
use crate::error::AppError;
use crate::security::Redacted;

/// Default `quinn` QUIC UDP listen address (`US-045`).
pub const DEFAULT_QUIC_LISTEN_ADDR: &str = "0.0.0.0:8444";
/// Default QUIC ALPN protocol identifier (`api-design.md` §2.3).
pub const DEFAULT_QUIC_ALPN_PROTOCOL: &str = "chat-v1-quic";
/// Default QUIC idle timeout in seconds (`330s` accommodates `300s` Mars Smart Heartbeat).
pub const DEFAULT_QUIC_IDLE_TIMEOUT_SECS: u64 = 330;
/// Default QUIC-to-WSS fallback deadline in milliseconds (`<= 2_000 ms`, `US-045`).
pub const DEFAULT_QUIC_FALLBACK_DEADLINE_MS: u64 = 2_000;
/// Default max events per Remote Client Telemetry upload batch (`api-design.md` §3.2 H).
pub const DEFAULT_TELEMETRY_MAX_BATCH_EVENTS: usize = 50;
/// Default bounded queue capacity for Telemetry ingestion (`US-043`).
pub const DEFAULT_TELEMETRY_QUEUE_CAPACITY: usize = 1_024;
/// Default retention window in days for monthly `telemetry_client_events` partitions.
pub const DEFAULT_TELEMETRY_RETENTION_DAYS: u16 = 90;

/// Gateway `quinn` QUIC UDP transport listener configuration (`US-045`, `ADR-010`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuicConfig {
    /// Enables the `quinn` QUIC listener alongside WSS (`QUIC_ENABLED`, default `false`).
    pub enabled: bool,
    /// UDP bind address (`QUIC_LISTEN_ADDR`, default `"0.0.0.0:8444"`).
    pub listen_addr: String,
    /// Advertised ALPN identifier (`QUIC_ALPN_PROTOCOL`, default `"chat-v1-quic"`).
    pub alpn_protocol: String,
    /// Path to PEM TLS certificate chain (`QUIC_TLS_CERT_PATH`).
    pub tls_cert_pem_path: Option<String>,
    /// Path to PEM TLS private key (`QUIC_TLS_KEY_PATH`, redacted).
    pub tls_key_pem_path: Option<Redacted<String>>,
    /// Connection idle timeout in seconds (`QUIC_IDLE_TIMEOUT_SECS`, `30..=600`, default `330`).
    pub idle_timeout_secs: u64,
    /// Client WSS fallback target deadline in ms (`QUIC_FALLBACK_DEADLINE_MS`, `200..=2000`).
    pub fallback_deadline_ms: u64,
}

impl Default for QuicConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            listen_addr: DEFAULT_QUIC_LISTEN_ADDR.to_owned(),
            alpn_protocol: DEFAULT_QUIC_ALPN_PROTOCOL.to_owned(),
            tls_cert_pem_path: None,
            tls_key_pem_path: None,
            idle_timeout_secs: DEFAULT_QUIC_IDLE_TIMEOUT_SECS,
            fallback_deadline_ms: DEFAULT_QUIC_FALLBACK_DEADLINE_MS,
        }
    }
}

impl QuicConfig {
    /// Loads and validates QUIC listener configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        Self::from_lookup(&optional_env)
    }

    /// Loads and validates QUIC listener configuration using an injectable lookup closure.
    pub fn from_lookup<F>(lookup: &F) -> Result<Self, AppError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let cfg = Self {
            enabled: parse_bool_lookup(lookup, "QUIC_ENABLED", false),
            listen_addr: lookup("QUIC_LISTEN_ADDR")
                .unwrap_or_else(|| DEFAULT_QUIC_LISTEN_ADDR.to_owned()),
            alpn_protocol: lookup("QUIC_ALPN_PROTOCOL")
                .unwrap_or_else(|| DEFAULT_QUIC_ALPN_PROTOCOL.to_owned()),
            tls_cert_pem_path: lookup("QUIC_TLS_CERT_PATH"),
            tls_key_pem_path: lookup("QUIC_TLS_KEY_PATH").map(Redacted::new),
            idle_timeout_secs: parse_lookup(
                lookup,
                "QUIC_IDLE_TIMEOUT_SECS",
                DEFAULT_QUIC_IDLE_TIMEOUT_SECS,
            )?
            .clamp(30, 600),
            fallback_deadline_ms: parse_lookup(
                lookup,
                "QUIC_FALLBACK_DEADLINE_MS",
                DEFAULT_QUIC_FALLBACK_DEADLINE_MS,
            )?
            .clamp(200, DEFAULT_QUIC_FALLBACK_DEADLINE_MS),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validates QUIC listener configuration invariants.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.listen_addr.trim().is_empty() || self.alpn_protocol.trim().is_empty() {
            return Err(AppError::InvalidInput {
                message: "QUIC_LISTEN_ADDR and QUIC_ALPN_PROTOCOL must not be empty".to_owned(),
            });
        }
        Ok(())
    }
}

/// Decoupled Zero-PII Remote Client Telemetry ingestion config (`US-043`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetryConfig {
    /// Enables telemetry ingestion endpoint (`TELEMETRY_ENABLED`, default `false`).
    pub enabled: bool,
    /// Maximum accepted events per request (`TELEMETRY_MAX_BATCH_EVENTS`, `1..=50`).
    pub max_batch_events: usize,
    /// Bounded async write-queue capacity (`TELEMETRY_QUEUE_CAPACITY`, `64..=16384`).
    pub queue_capacity: usize,
    /// Monthly partition retention window in days (`TELEMETRY_RETENTION_DAYS`, `30..=90`).
    pub retention_days: u16,
    /// Optional ingestion collector secret (`TELEMETRY_INGEST_SECRET`, redacted).
    pub ingest_secret: Option<Redacted<String>>,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_batch_events: DEFAULT_TELEMETRY_MAX_BATCH_EVENTS,
            queue_capacity: DEFAULT_TELEMETRY_QUEUE_CAPACITY,
            retention_days: DEFAULT_TELEMETRY_RETENTION_DAYS,
            ingest_secret: None,
        }
    }
}

impl TelemetryConfig {
    /// Loads and validates telemetry configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        Self::from_lookup(&optional_env)
    }

    /// Loads and validates telemetry configuration using an injectable lookup closure.
    pub fn from_lookup<F>(lookup: &F) -> Result<Self, AppError>
    where
        F: Fn(&str) -> Option<String>,
    {
        Ok(Self {
            enabled: parse_bool_lookup(lookup, "TELEMETRY_ENABLED", false),
            max_batch_events: parse_lookup(
                lookup,
                "TELEMETRY_MAX_BATCH_EVENTS",
                DEFAULT_TELEMETRY_MAX_BATCH_EVENTS,
            )?
            .clamp(1, DEFAULT_TELEMETRY_MAX_BATCH_EVENTS),
            queue_capacity: parse_lookup(
                lookup,
                "TELEMETRY_QUEUE_CAPACITY",
                DEFAULT_TELEMETRY_QUEUE_CAPACITY,
            )?
            .clamp(64, 16_384),
            retention_days: parse_lookup(
                lookup,
                "TELEMETRY_RETENTION_DAYS",
                DEFAULT_TELEMETRY_RETENTION_DAYS,
            )?
            .clamp(30, DEFAULT_TELEMETRY_RETENTION_DAYS),
            ingest_secret: lookup("TELEMETRY_INGEST_SECRET").map(Redacted::new),
        })
    }
}

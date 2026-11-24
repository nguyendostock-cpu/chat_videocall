//! Phase 4 cluster, sharding, multi-region media, QUIC & telemetry configurations (`WP-32`, `ADR-010`).
//!
//! All defaults keep Phase 1–3 single-node behavior unchanged until explicitly enabled via env vars.

use crate::config::{optional_env, parse_bool_lookup, parse_lookup};
pub use crate::config_phase4_transport::{
    DEFAULT_QUIC_ALPN_PROTOCOL, DEFAULT_QUIC_FALLBACK_DEADLINE_MS, DEFAULT_QUIC_IDLE_TIMEOUT_SECS,
    DEFAULT_QUIC_LISTEN_ADDR, DEFAULT_TELEMETRY_MAX_BATCH_EVENTS, DEFAULT_TELEMETRY_QUEUE_CAPACITY,
    DEFAULT_TELEMETRY_RETENTION_DAYS, QuicConfig, TelemetryConfig,
};
use crate::error::AppError;
use crate::security::Redacted;

/// Default node identifier in a multi-node `ClusterBroker` topology (`US-043`).
pub const DEFAULT_CLUSTER_NODE_ID: &str = "node-1";
/// Minimum required length (bytes/chars after trim) for `CLUSTER_SHARED_SECRET` (`SEC-G4-M02`).
pub const MIN_CLUSTER_SHARED_SECRET_LEN: usize = 32;
/// Default max concurrent waiters per `SingleflightCoalescer` key (`US-043`).
pub const DEFAULT_SINGLEFLIGHT_MAX_WAITERS: usize = 1_024;
/// Default `SingleflightCoalescer` timeout in milliseconds (`US-043`).
pub const DEFAULT_SINGLEFLIGHT_TIMEOUT_MS: u64 = 5_000;
/// Default max acceptable read-replica replication lag in milliseconds (`US-044`).
pub const DEFAULT_MAX_REPLICA_LAG_MS: u64 = 2_000;
/// Default `PostgreSQL` WAL archive interval in seconds (`900s` = `15m` RPO, `US-044`).
pub const DEFAULT_WAL_ARCHIVE_INTERVAL_SECS: u64 = 900;
/// Default local media region code (`US-044`).
pub const DEFAULT_MEDIA_LOCAL_REGION: &str = "ap-southeast";
/// Default maximum region failover deadline in seconds (`<= 30s`, `US-044`).
pub const DEFAULT_MEDIA_FAILOVER_TIMEOUT_SECS: u64 = 30;
/// Default SFU per-core CPU threshold percentage before routing failover (`<= 70%`, `US-044`).
pub const DEFAULT_MEDIA_MAX_SFU_CPU_PCT: u8 = 70;

/// Multi-node Stateless Gateway `ClusterBroker` and `SingleflightCoalescer` config (`US-043`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterConfig {
    /// Enables inter-node `ClusterBroker` TCP Pub/Sub (`CLUSTER_ENABLED`, default `false`).
    pub enabled: bool,
    /// Stable node identifier within the cluster (`CLUSTER_NODE_ID`, default `"node-1"`).
    pub node_id: String,
    /// Optional TCP bind address for peer broker connections (`CLUSTER_BROKER_LISTEN_ADDR`).
    pub broker_listen_addr: Option<String>,
    /// Comma-separated peer broker endpoints (`CLUSTER_BROKER_PEERS`).
    pub broker_peers: Vec<String>,
    /// Shared HMAC-SHA256 secret protecting cluster frames (`CLUSTER_SHARED_SECRET`, required
    /// `>= 32` chars without `CHANGE_ME` when `CLUSTER_ENABLED=true`, `SEC-G4-M02`).
    pub shared_secret: Option<Redacted<String>>,
    /// Bounded waiter cap per singleflight key (`CLUSTER_SINGLEFLIGHT_MAX_WAITERS`, `16..=8192`).
    pub singleflight_max_waiters: usize,
    /// Singleflight leader execution timeout in ms (`CLUSTER_SINGLEFLIGHT_TIMEOUT_MS`, `100..=30000`).
    pub singleflight_timeout_ms: u64,
}

impl Default for ClusterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            node_id: DEFAULT_CLUSTER_NODE_ID.to_owned(),
            broker_listen_addr: None,
            broker_peers: Vec::new(),
            shared_secret: None,
            singleflight_max_waiters: DEFAULT_SINGLEFLIGHT_MAX_WAITERS,
            singleflight_timeout_ms: DEFAULT_SINGLEFLIGHT_TIMEOUT_MS,
        }
    }
}

impl ClusterConfig {
    /// Loads and validates cluster configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        Self::from_lookup(&optional_env)
    }

    /// Loads and validates cluster configuration using an injectable lookup closure.
    pub fn from_lookup<F>(lookup: &F) -> Result<Self, AppError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let cfg = Self {
            enabled: parse_bool_lookup(lookup, "CLUSTER_ENABLED", false),
            node_id: lookup("CLUSTER_NODE_ID")
                .unwrap_or_else(|| DEFAULT_CLUSTER_NODE_ID.to_owned()),
            broker_listen_addr: lookup("CLUSTER_BROKER_LISTEN_ADDR"),
            broker_peers: parse_csv_list(lookup("CLUSTER_BROKER_PEERS")),
            shared_secret: lookup("CLUSTER_SHARED_SECRET").map(Redacted::new),
            singleflight_max_waiters: parse_lookup(
                lookup,
                "CLUSTER_SINGLEFLIGHT_MAX_WAITERS",
                DEFAULT_SINGLEFLIGHT_MAX_WAITERS,
            )?
            .clamp(16, 8_192),
            singleflight_timeout_ms: parse_lookup(
                lookup,
                "CLUSTER_SINGLEFLIGHT_TIMEOUT_MS",
                DEFAULT_SINGLEFLIGHT_TIMEOUT_MS,
            )?
            .clamp(100, 30_000),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validates cluster configuration invariants.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.node_id.trim().is_empty() {
            return Err(AppError::InvalidInput {
                message: "CLUSTER_NODE_ID must not be empty".to_owned(),
            });
        }
        if self.enabled {
            if self.broker_listen_addr.is_none() {
                return Err(AppError::InvalidInput {
                    message: "CLUSTER_BROKER_LISTEN_ADDR is required when CLUSTER_ENABLED=true"
                        .to_owned(),
                });
            }
            validate_cluster_shared_secret(self.shared_secret.as_ref())?;
        }
        Ok(())
    }
}

/// `PostgreSQL` sharding, read-replica routing & WAL archiving config (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardConfig {
    /// Enables multi-shard routing via `ShardRouter` (`SHARDING_ENABLED`, default `false`).
    pub sharding_enabled: bool,
    /// Default shard ID when single-node or unmapped (`SHARD_DEFAULT_ID`, `>= 0`, default `0`).
    pub default_shard_id: i16,
    /// Comma-separated read-replica `PostgreSQL` DSNs (`DB_READ_REPLICA_URLS`, redacted).
    pub read_replica_urls: Vec<Redacted<String>>,
    /// Maximum replica lag before falling back to primary (`SHARD_MAX_REPLICA_LAG_MS`, `100..=60000`).
    pub max_replica_lag_ms: u64,
    /// WAL archive target interval in seconds (`WAL_ARCHIVE_INTERVAL_SECS`, `60..=900`).
    pub wal_archive_interval_secs: u64,
}

impl Default for ShardConfig {
    fn default() -> Self {
        Self {
            sharding_enabled: false,
            default_shard_id: 0,
            read_replica_urls: Vec::new(),
            max_replica_lag_ms: DEFAULT_MAX_REPLICA_LAG_MS,
            wal_archive_interval_secs: DEFAULT_WAL_ARCHIVE_INTERVAL_SECS,
        }
    }
}

impl ShardConfig {
    /// Loads and validates sharding configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        Self::from_lookup(&optional_env)
    }

    /// Loads and validates sharding configuration using an injectable lookup closure.
    pub fn from_lookup<F>(lookup: &F) -> Result<Self, AppError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let cfg = Self {
            sharding_enabled: parse_bool_lookup(lookup, "SHARDING_ENABLED", false),
            default_shard_id: parse_lookup(lookup, "SHARD_DEFAULT_ID", 0_i16)?,
            read_replica_urls: parse_csv_list(lookup("DB_READ_REPLICA_URLS"))
                .into_iter()
                .map(Redacted::new)
                .collect(),
            max_replica_lag_ms: parse_lookup(
                lookup,
                "SHARD_MAX_REPLICA_LAG_MS",
                DEFAULT_MAX_REPLICA_LAG_MS,
            )?
            .clamp(100, 60_000),
            wal_archive_interval_secs: parse_lookup(
                lookup,
                "WAL_ARCHIVE_INTERVAL_SECS",
                DEFAULT_WAL_ARCHIVE_INTERVAL_SECS,
            )?
            .clamp(60, DEFAULT_WAL_ARCHIVE_INTERVAL_SECS),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validates shard invariants.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.default_shard_id < 0 {
            return Err(AppError::InvalidInput {
                message: format!(
                    "SHARD_DEFAULT_ID must be >= 0, got {}",
                    self.default_shard_id
                ),
            });
        }
        Ok(())
    }
}

/// Multi-region Geo-SFU / TURN routing & TURN IP-binding config (`US-044`, `SEC-G2-L01`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionMediaConfig {
    /// Enables multi-region Geo-SFU/TURN selection (`MEDIA_MULTI_REGION_ENABLED`, default `false`).
    pub multi_region_enabled: bool,
    /// Local deployment region code (`MEDIA_LOCAL_REGION`, `^[a-z0-9-]{2,32}$`).
    pub local_region: String,
    /// Maximum region healthcheck failover deadline in secs (`MEDIA_REGION_FAILOVER_TIMEOUT_SECS`, `5..=30`).
    pub failover_timeout_secs: u64,
    /// Maximum SFU CPU core percentage before steering traffic away (`MEDIA_REGION_MAX_SFU_CPU_PCT`, `10..=95`).
    pub max_sfu_cpu_pct: u8,
    /// Binds ephemeral TURN usernames to hashed client IP (`TURN_IP_BINDING_ENABLED`, default `true`).
    pub turn_ip_binding_enabled: bool,
    /// Optional salt for Zero-PII TURN client IP hash (`TURN_IP_BINDING_SALT`, redacted).
    pub turn_ip_binding_salt: Option<Redacted<String>>,
}

impl Default for RegionMediaConfig {
    fn default() -> Self {
        Self {
            multi_region_enabled: false,
            local_region: DEFAULT_MEDIA_LOCAL_REGION.to_owned(),
            failover_timeout_secs: DEFAULT_MEDIA_FAILOVER_TIMEOUT_SECS,
            max_sfu_cpu_pct: DEFAULT_MEDIA_MAX_SFU_CPU_PCT,
            turn_ip_binding_enabled: true,
            turn_ip_binding_salt: None,
        }
    }
}

impl RegionMediaConfig {
    /// Loads and validates multi-region media configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        Self::from_lookup(&optional_env)
    }

    /// Loads and validates multi-region media configuration using an injectable lookup closure.
    pub fn from_lookup<F>(lookup: &F) -> Result<Self, AppError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let cfg = Self {
            multi_region_enabled: parse_bool_lookup(lookup, "MEDIA_MULTI_REGION_ENABLED", false),
            local_region: lookup("MEDIA_LOCAL_REGION")
                .unwrap_or_else(|| DEFAULT_MEDIA_LOCAL_REGION.to_owned()),
            failover_timeout_secs: parse_lookup(
                lookup,
                "MEDIA_REGION_FAILOVER_TIMEOUT_SECS",
                DEFAULT_MEDIA_FAILOVER_TIMEOUT_SECS,
            )?
            .clamp(5, DEFAULT_MEDIA_FAILOVER_TIMEOUT_SECS),
            max_sfu_cpu_pct: parse_lookup(
                lookup,
                "MEDIA_REGION_MAX_SFU_CPU_PCT",
                DEFAULT_MEDIA_MAX_SFU_CPU_PCT,
            )?
            .clamp(10, 95),
            turn_ip_binding_enabled: parse_bool_lookup(lookup, "TURN_IP_BINDING_ENABLED", true),
            turn_ip_binding_salt: lookup("TURN_IP_BINDING_SALT").map(Redacted::new),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validates region code syntax (`^[a-z0-9-]{2,32}$`).
    pub fn validate(&self) -> Result<(), AppError> {
        let len = self.local_region.len();
        let valid_chars = self
            .local_region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !(2..=32).contains(&len) || !valid_chars {
            return Err(AppError::InvalidInput {
                message: "MEDIA_LOCAL_REGION must match ^[a-z0-9-]{2,32}$".to_owned(),
            });
        }
        Ok(())
    }
}

fn validate_cluster_shared_secret(secret: Option<&Redacted<String>>) -> Result<(), AppError> {
    let Some(secret) = secret else {
        return Err(AppError::InvalidInput {
            message: "CLUSTER_SHARED_SECRET is required when CLUSTER_ENABLED=true".to_owned(),
        });
    };
    let raw = secret.expose();
    if raw.trim().len() < MIN_CLUSTER_SHARED_SECRET_LEN {
        return Err(AppError::InvalidInput {
            message: format!(
                "CLUSTER_SHARED_SECRET must be at least {MIN_CLUSTER_SHARED_SECRET_LEN} characters when CLUSTER_ENABLED=true"
            ),
        });
    }
    if raw.to_ascii_uppercase().contains("CHANGE_ME") {
        return Err(AppError::InvalidInput {
            message: "CLUSTER_SHARED_SECRET must not contain placeholder 'CHANGE_ME'".to_owned(),
        });
    }
    Ok(())
}

fn parse_csv_list(raw: Option<String>) -> Vec<String> {
    raw.map(|value| {
        value
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default()
}

#[cfg(test)]
#[path = "config_phase4_tests.rs"]
mod tests;

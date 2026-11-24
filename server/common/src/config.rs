//! Static startup config and lock-free `SIGHUP`-reloadable `RuntimeConfig` (`arc-swap`).

use std::sync::Arc;

use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};

pub use crate::config_phase4::{
    ClusterConfig, DEFAULT_CLUSTER_NODE_ID, DEFAULT_MAX_REPLICA_LAG_MS,
    DEFAULT_MEDIA_FAILOVER_TIMEOUT_SECS, DEFAULT_MEDIA_LOCAL_REGION, DEFAULT_MEDIA_MAX_SFU_CPU_PCT,
    DEFAULT_QUIC_ALPN_PROTOCOL, DEFAULT_QUIC_FALLBACK_DEADLINE_MS, DEFAULT_QUIC_IDLE_TIMEOUT_SECS,
    DEFAULT_QUIC_LISTEN_ADDR, DEFAULT_SINGLEFLIGHT_MAX_WAITERS, DEFAULT_SINGLEFLIGHT_TIMEOUT_MS,
    DEFAULT_TELEMETRY_MAX_BATCH_EVENTS, DEFAULT_TELEMETRY_QUEUE_CAPACITY,
    DEFAULT_TELEMETRY_RETENTION_DAYS, DEFAULT_WAL_ARCHIVE_INTERVAL_SECS,
    MIN_CLUSTER_SHARED_SECRET_LEN, QuicConfig, RegionMediaConfig, ShardConfig, TelemetryConfig,
};
pub use crate::env_lookup::{
    optional_env, parse_bool_lookup, parse_first_lookup, parse_lookup, required_lookup,
};
use crate::error::AppError;
pub use crate::sfu_config::{
    DEFAULT_SFU_ANNOUNCED_IP, DEFAULT_SFU_EMPTY_ROOM_TIMEOUT_SECS, DEFAULT_SFU_ENABLED,
    DEFAULT_SFU_JOIN_TOKEN_TTL_SECS, DEFAULT_SFU_MAX_PARTICIPANTS_PER_ROOM, DEFAULT_SFU_MAX_ROOMS,
    DEFAULT_SFU_SIGNALING_ENDPOINT, DEFAULT_SFU_UDP_PORT_MAX, DEFAULT_SFU_UDP_PORT_MIN,
    DEFAULT_SFU_WORKER_COUNT, MAX_SFU_JOIN_TOKEN_TTL_SECS, MAX_SFU_PARTICIPANTS_PER_ROOM,
    MAX_SFU_WORKER_COUNT, MIN_SFU_JOIN_TOKEN_TTL_SECS, MIN_SFU_PARTICIPANTS_PER_ROOM,
    MIN_SFU_WORKER_COUNT, SfuConfig,
};
pub use crate::turn_push_config::{
    DEFAULT_TURN_DOMAIN, DEFAULT_TURN_MAX_BPS, DEFAULT_TURN_REALM, DEFAULT_TURN_TTL_SECS,
    MAX_TURN_TTL_SECS, MIN_TURN_TTL_SECS, PushDispatchConfig, TurnServerConfig,
};

/// Minimum allowed server message TTL in days (`G1-D2`).
pub const MIN_TTL_DAYS: u16 = 7;
/// Default server message TTL in days (`G1-D2`).
pub const DEFAULT_TTL_DAYS: u16 = 14;
/// Maximum allowed server message TTL in days (`G1-D2`).
pub const MAX_TTL_DAYS: u16 = 30;
/// Maximum text message body length in bytes (16 KiB).
pub const MAX_TEXT_BYTES: u32 = 16_384;
/// Maximum attachment size in bytes (25 MiB).
pub const MAX_ATTACHMENT_BYTES: u64 = 26_214_400;
/// Maximum daily media upload quota per user in bytes (100 MiB).
pub const MAX_DAILY_MEDIA_QUOTA_BYTES: u64 = 104_857_600;
/// Minimum allowed call initiations per minute per user (`US-017`).
pub const MIN_CALLS_PER_MIN: u32 = 1;
/// Default maximum call initiations per minute per user (`US-017`).
pub const DEFAULT_MAX_CALLS_PER_MIN: u32 = 5;
/// Maximum allowed call initiations per minute per user (`US-017`).
pub const MAX_CALLS_PER_MIN: u32 = 60;

/// Dynamically reloadable runtime settings (`SIGHUP` / `admin-cli config reload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeConfig {
    /// Server message retention window in days (`7..=30`, default `14`).
    pub server_ttl_days: u16,
    /// Whether uninvited public signup is enabled (`ALLOW_PUBLIC_SIGNUP`, `G1-D3`).
    pub allow_public_signup: bool,
    /// Whether the node is actively draining connections (`SIGTERM` or manual drain).
    pub is_draining: bool,
    /// Edit window for text messages in seconds (default 24h = 86,400s).
    pub edit_window_secs: u64,
    /// Per-connection WebSocket send buffer cap in bytes (`64-128 KiB`).
    pub ws_conn_send_cap_bytes: usize,
    /// Global WebSocket send buffer cap in bytes (`128 MiB` VPS 2GB / `256 MiB` VPS 4GB).
    pub ws_global_send_cap_bytes: usize,
    /// Max concurrent Argon2id hashes (`2` on VPS 2GB, `3-4` on VPS 4GB).
    pub argon2_max_concurrency: usize,
    /// Maximum messages allowed per 10 seconds per user.
    pub ws_msgs_per_10s: u32,
    /// Maximum new call initiations allowed per minute per user (`1..=60`, default `5`).
    #[serde(default = "default_max_calls_per_min")]
    pub max_calls_per_min: u32,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            server_ttl_days: DEFAULT_TTL_DAYS,
            allow_public_signup: false,
            is_draining: false,
            edit_window_secs: 86_400,
            ws_conn_send_cap_bytes: 128 * 1024,
            ws_global_send_cap_bytes: 128 * 1024 * 1024,
            argon2_max_concurrency: 2,
            ws_msgs_per_10s: 30,
            max_calls_per_min: DEFAULT_MAX_CALLS_PER_MIN,
        }
    }
}

impl RuntimeConfig {
    /// Validates runtime invariants (TTL `7..=30`, non-zero caps, concurrency & call rate).
    pub fn validate(&self) -> Result<(), AppError> {
        if !(MIN_TTL_DAYS..=MAX_TTL_DAYS).contains(&self.server_ttl_days) {
            return Err(AppError::InvalidInput {
                message: format!(
                    "server_ttl_days must be within {MIN_TTL_DAYS}..={MAX_TTL_DAYS}, got {}",
                    self.server_ttl_days
                ),
            });
        }
        if self.ws_conn_send_cap_bytes < 64 * 1024 || self.ws_conn_send_cap_bytes > 128 * 1024 {
            return Err(AppError::InvalidInput {
                message: "ws_conn_send_cap_bytes must be within 64 KiB..=128 KiB".to_owned(),
            });
        }
        if self.ws_global_send_cap_bytes < self.ws_conn_send_cap_bytes {
            return Err(AppError::InvalidInput {
                message: "ws_global_send_cap_bytes must be >= ws_conn_send_cap_bytes".to_owned(),
            });
        }
        if self.argon2_max_concurrency == 0 || self.argon2_max_concurrency > 8 {
            return Err(AppError::InvalidInput {
                message: "argon2_max_concurrency must be within 1..=8".to_owned(),
            });
        }
        if !(MIN_CALLS_PER_MIN..=MAX_CALLS_PER_MIN).contains(&self.max_calls_per_min) {
            return Err(AppError::InvalidInput {
                message: format!(
                    "max_calls_per_min must be within {MIN_CALLS_PER_MIN}..={MAX_CALLS_PER_MIN}, got {}",
                    self.max_calls_per_min
                ),
            });
        }
        Ok(())
    }
}

/// Lock-free handle holding the active `RuntimeConfig` for hot `SIGHUP` reloads.
#[derive(Debug)]
pub struct RuntimeConfigStore {
    inner: ArcSwap<RuntimeConfig>,
}

impl RuntimeConfigStore {
    /// Creates a new store after validating the initial config.
    pub fn new(initial: RuntimeConfig) -> Result<Self, AppError> {
        initial.validate()?;
        Ok(Self {
            inner: ArcSwap::from_pointee(initial),
        })
    }

    /// Reads a lock-free snapshot of the current runtime configuration.
    #[must_use]
    pub fn load(&self) -> Arc<RuntimeConfig> {
        self.inner.load_full()
    }

    /// Atomically swaps in a validated replacement configuration.
    pub fn reload(&self, next: RuntimeConfig) -> Result<(), AppError> {
        next.validate()?;
        self.inner.store(Arc::new(next));
        Ok(())
    }

    /// Atomically flips `is_draining` without mutating other runtime fields.
    pub fn set_draining(&self, draining: bool) {
        let mut updated = (*self.load()).clone();
        updated.is_draining = draining;
        self.inner.store(Arc::new(updated));
    }
}

const fn default_max_calls_per_min() -> u32 {
    DEFAULT_MAX_CALLS_PER_MIN
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;

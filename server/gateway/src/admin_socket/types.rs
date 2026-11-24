//! Types, response DTOs and config reload contracts for the local admin socket (`US-042`).

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use chat_common::config::RuntimeConfig;
use chat_common::error::AppError;

use super::domain::{parse_bool_flag, parse_env_file};

/// Environment variable overriding the `.env` file path reloaded on `SIGHUP` / `config-reload`.
pub const CONFIG_ENV_FILE_VAR: &str = "CHAT_CONFIG_ENV_FILE";
/// Default systemd `EnvironmentFile` path read on hot-reload when present (`HRK-G3-03`).
pub const DEFAULT_CONFIG_ENV_FILE: &str = "/etc/chat-server/chat-gateway.env";

/// Default Unix domain socket path on Linux/macOS (`api-design.md` §3.2 G).
pub const DEFAULT_ADMIN_UNIX_SOCKET: &str = "/run/chat-server/admin.sock";
/// Default loopback TCP address on non-Unix hosts (Windows dev/test).
pub const DEFAULT_ADMIN_WINDOWS_ADDR: &str = "127.0.0.1:9092";
/// Maximum HTTP request line / body size accepted on the local admin socket (64 KiB).
pub(crate) const MAX_ADMIN_FRAME_BYTES: usize = 64 * 1024;
/// Default one-time admin password-reset token lifetime in minutes.
pub(crate) const ADMIN_RESET_TTL_MINUTES: i64 = 15;

/// Parsed, validated admin command routed from the minimal HTTP/1.1 request line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdminCommand {
    Stats,
    ClusterStatus,
    ConfigReload,
    KickUser(Uuid),
    ResetPasswordToken(Uuid),
    RevokeDevice(Uuid),
}

/// Live operational statistics returned by `GET /admin/v1/stats`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminStatsResponse {
    pub active_ws_connections: usize,
    pub global_ws_send_buffer_bytes: usize,
    pub global_ws_send_cap_bytes: usize,
    pub in_flight_ws_commands: usize,
    pub is_draining: bool,
    pub server_ttl_days: u16,
    pub allow_public_signup: bool,
    pub argon2_max_concurrency: usize,
    pub rate_limit_tracked_keys: usize,
    pub uptime_secs: u64,
    #[serde(default)]
    pub sfu_enabled: bool,
    #[serde(default)]
    pub sfu_active_rooms: usize,
    #[serde(default)]
    pub sfu_active_participants: usize,
    #[serde(default)]
    pub sfu_active_workers: usize,
    #[serde(default)]
    pub singleflight_coalesced_requests: u64,
    #[serde(default)]
    pub quic_active_connections: usize,
}

/// Live Phase 4 cluster, sharding, singleflight, and QUIC status returned by `GET /admin/v1/cluster/status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminClusterStatusResponse {
    pub cluster_enabled: bool,
    pub node_id: String,
    pub broker: Option<chat_sync_engine::broker::ClusterBrokerStatus>,
    pub shard_count: usize,
    pub shards: Vec<chat_sync_engine::sharding::ShardRange>,
    pub read_replica: chat_sync_engine::sharding::ReplicaPoolSnapshot,
    pub singleflight_in_flight_keys: usize,
    pub singleflight_total_requests: u64,
    pub singleflight_leader_executions: u64,
    pub singleflight_coalesced_requests: u64,
    pub quic_enabled: bool,
    pub quic_active_connections: usize,
}

/// Response returned by `POST /admin/v1/users/{user_id}/kick`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminKickResponse {
    pub user_id: Uuid,
    pub revoked_devices: usize,
}

/// Response returned by `POST /admin/v1/devices/{device_id}/revoke`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminRevokeDeviceResponse {
    pub device_id: Uuid,
    pub revoked: bool,
}

/// Response returned by `POST /admin/v1/users/{user_id}/reset-password-token`.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminResetPasswordTokenResponse {
    pub user_id: Uuid,
    pub reset_token: String,
    pub expires_at: DateTime<Utc>,
}

impl fmt::Debug for AdminResetPasswordTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdminResetPasswordTokenResponse")
            .field("user_id", &self.user_id)
            .field("reset_token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Response returned by `POST /admin/v1/config/reload`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminConfigReloadResponse {
    pub reloaded: bool,
    pub server_ttl_days: u16,
    pub allow_public_signup: bool,
    pub is_draining: bool,
}

/// Revoked `(user_id, device_id, session_ver)` tuple produced by admin kick/revoke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdminRevokedDevice {
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub session_ver: u32,
}

/// Hook invoked by `POST /admin/v1/config/reload` (`SIGHUP` equivalent) to load fresh settings.
pub trait ConfigReloadProvider: Send + Sync + fmt::Debug {
    /// Returns the updated [`RuntimeConfig`] to swap into [`RuntimeConfigStore`].
    fn load_updated_config(&self, current: &RuntimeConfig) -> Result<RuntimeConfig, AppError>;
}

/// Default config reload provider reading the on-disk `.env` file (`CHAT_CONFIG_ENV_FILE`,
/// defaulting to `/etc/chat-server/chat-gateway.env` if present) with fallback to process env.
#[derive(Debug, Default, Clone)]
pub struct EnvConfigReloadProvider {
    env_file_path: Option<PathBuf>,
}

impl EnvConfigReloadProvider {
    /// Creates a reload provider using `CHAT_CONFIG_ENV_FILE` or [`DEFAULT_CONFIG_ENV_FILE`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            env_file_path: None,
        }
    }

    /// Creates a reload provider bound to an explicit `.env` file path (for tests/custom layouts).
    #[must_use]
    pub fn with_env_file(path: impl Into<PathBuf>) -> Self {
        Self {
            env_file_path: Some(path.into()),
        }
    }

    fn resolve_env_file_path(&self) -> PathBuf {
        if let Some(ref explicit) = self.env_file_path {
            return explicit.clone();
        }
        std::env::var(CONFIG_ENV_FILE_VAR)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map_or_else(|| PathBuf::from(DEFAULT_CONFIG_ENV_FILE), PathBuf::from)
    }
}

impl ConfigReloadProvider for EnvConfigReloadProvider {
    fn load_updated_config(&self, current: &RuntimeConfig) -> Result<RuntimeConfig, AppError> {
        let env_path = self.resolve_env_file_path();
        let file_vars = if env_path.exists() {
            let raw = std::fs::read_to_string(&env_path)
                .map_err(|err| AppError::Storage(Box::new(err)))?;
            parse_env_file(&raw)
        } else {
            HashMap::new()
        };

        let mut next = current.clone();
        apply_runtime_overrides(&mut next, &file_vars);
        next.validate()?;
        Ok(next)
    }
}

fn lookup_override(file_vars: &HashMap<String, String>, key: &str) -> Option<String> {
    if let Some(val) = file_vars.get(key) {
        return Some(val.clone());
    }
    std::env::var(key).ok()
}

fn apply_runtime_overrides(next: &mut RuntimeConfig, file_vars: &HashMap<String, String>) {
    if let Some(raw) = lookup_override(file_vars, "SERVER_TTL_DAYS")
        && let Ok(parsed) = raw.trim().parse::<u16>()
    {
        next.server_ttl_days = parsed;
    }
    if let Some(raw) = lookup_override(file_vars, "ALLOW_PUBLIC_SIGNUP")
        && let Some(val) = parse_bool_flag(&raw)
    {
        next.allow_public_signup = val;
    }
    if let Some(raw) = lookup_override(file_vars, "SERVER_DRAINING")
        && let Some(val) = parse_bool_flag(&raw)
    {
        next.is_draining = val;
    }
    if let Some(raw) = lookup_override(file_vars, "ARGON2_MAX_CONCURRENCY")
        && let Ok(parsed) = raw.trim().parse::<usize>()
    {
        next.argon2_max_concurrency = parsed;
    }
    apply_runtime_tuning_overrides(next, file_vars);
}

fn apply_runtime_tuning_overrides(next: &mut RuntimeConfig, file_vars: &HashMap<String, String>) {
    if let Some(raw) = lookup_override(file_vars, "EDIT_WINDOW_SECS")
        && let Ok(parsed) = raw.trim().parse::<u64>()
    {
        next.edit_window_secs = parsed;
    }
    if let Some(raw) = lookup_override(file_vars, "WS_CONN_SEND_CAP_BYTES")
        && let Ok(parsed) = raw.trim().parse::<usize>()
    {
        next.ws_conn_send_cap_bytes = parsed;
    }
    if let Some(raw) = lookup_override(file_vars, "WS_GLOBAL_SEND_CAP_BYTES")
        && let Ok(parsed) = raw.trim().parse::<usize>()
    {
        next.ws_global_send_cap_bytes = parsed;
    }
    if let Some(raw) = lookup_override(file_vars, "WS_MSGS_PER_10S")
        && let Ok(parsed) = raw.trim().parse::<u32>()
    {
        next.ws_msgs_per_10s = parsed;
    }
}

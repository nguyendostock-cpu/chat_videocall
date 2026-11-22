//! Types, response DTOs and config reload contracts for the local admin socket (`US-042`).

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use chat_common::config::RuntimeConfig;
use chat_common::error::AppError;

use super::domain::parse_bool_flag;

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

/// Default config reload provider re-reading environment overrides (`SERVER_TTL_DAYS`,
/// `ALLOW_PUBLIC_SIGNUP`, `SERVER_DRAINING`, `ARGON2_MAX_CONCURRENCY`).
#[derive(Debug, Default, Clone, Copy)]
pub struct EnvConfigReloadProvider;

impl ConfigReloadProvider for EnvConfigReloadProvider {
    fn load_updated_config(&self, current: &RuntimeConfig) -> Result<RuntimeConfig, AppError> {
        let mut next = current.clone();
        if let Ok(raw_ttl) = std::env::var("SERVER_TTL_DAYS")
            && let Ok(parsed) = raw_ttl.trim().parse::<u16>()
        {
            next.server_ttl_days = parsed;
        }
        if let Ok(raw_signup) = std::env::var("ALLOW_PUBLIC_SIGNUP")
            && let Some(val) = parse_bool_flag(&raw_signup)
        {
            next.allow_public_signup = val;
        }
        if let Ok(raw_drain) = std::env::var("SERVER_DRAINING")
            && let Some(val) = parse_bool_flag(&raw_drain)
        {
            next.is_draining = val;
        }
        if let Ok(raw_argon) = std::env::var("ARGON2_MAX_CONCURRENCY")
            && let Ok(parsed) = raw_argon.trim().parse::<usize>()
        {
            next.argon2_max_concurrency = parsed;
        }
        next.validate()?;
        Ok(next)
    }
}

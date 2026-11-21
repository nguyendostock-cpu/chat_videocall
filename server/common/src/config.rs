//! Static startup config and lock-free `SIGHUP`-reloadable `RuntimeConfig` (`arc-swap`).

use std::sync::Arc;

use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};

use crate::error::AppError;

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
        }
    }
}

impl RuntimeConfig {
    /// Validates runtime invariants (TTL `7..=30`, non-zero caps & concurrency).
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

#[cfg(test)]
mod tests {
    use super::{DEFAULT_TTL_DAYS, RuntimeConfig, RuntimeConfigStore};

    #[test]
    fn runtime_config_rejects_ttl_outside_7_to_30_days() {
        // Arrange
        let too_low = RuntimeConfig {
            server_ttl_days: 6,
            ..RuntimeConfig::default()
        };
        let too_high = RuntimeConfig {
            server_ttl_days: 31,
            ..RuntimeConfig::default()
        };

        // Act & Assert
        assert!(too_low.validate().is_err());
        assert!(too_high.validate().is_err());
    }

    #[test]
    fn runtime_config_store_reloads_and_sets_draining_atomically() {
        // Arrange
        let store = RuntimeConfigStore::new(RuntimeConfig::default()).expect("default valid");
        assert_eq!(store.load().server_ttl_days, DEFAULT_TTL_DAYS);
        assert!(!store.load().allow_public_signup);

        // Act
        store
            .reload(RuntimeConfig {
                server_ttl_days: 30,
                allow_public_signup: true,
                ..RuntimeConfig::default()
            })
            .expect("reload must succeed");
        store.set_draining(true);

        // Assert
        let current = store.load();
        assert_eq!(current.server_ttl_days, 30);
        assert!(current.allow_public_signup);
        assert!(current.is_draining);
    }
}

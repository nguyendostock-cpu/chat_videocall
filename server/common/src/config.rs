//! Static startup config and lock-free `SIGHUP`-reloadable `RuntimeConfig` (`arc-swap`).

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::security::Redacted;
pub use crate::sfu_config::{
    DEFAULT_SFU_ANNOUNCED_IP, DEFAULT_SFU_EMPTY_ROOM_TIMEOUT_SECS, DEFAULT_SFU_ENABLED,
    DEFAULT_SFU_JOIN_TOKEN_TTL_SECS, DEFAULT_SFU_MAX_PARTICIPANTS_PER_ROOM, DEFAULT_SFU_MAX_ROOMS,
    DEFAULT_SFU_SIGNALING_ENDPOINT, DEFAULT_SFU_UDP_PORT_MAX, DEFAULT_SFU_UDP_PORT_MIN,
    DEFAULT_SFU_WORKER_COUNT, MAX_SFU_JOIN_TOKEN_TTL_SECS, MAX_SFU_PARTICIPANTS_PER_ROOM,
    MAX_SFU_WORKER_COUNT, MIN_SFU_JOIN_TOKEN_TTL_SECS, MIN_SFU_PARTICIPANTS_PER_ROOM,
    MIN_SFU_WORKER_COUNT, SfuConfig,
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
/// Default public `coturn` domain (`US-037`).
pub const DEFAULT_TURN_DOMAIN: &str = "turn.localhost";
/// Default `coturn` authentication realm (`US-037`).
pub const DEFAULT_TURN_REALM: &str = "turn.localhost";
/// Minimum clamped TURN credential TTL in seconds (1 hour).
pub const MIN_TURN_TTL_SECS: u64 = 3_600;
/// Default TURN credential TTL in seconds (12 hours, `api-design.md` §3.2 F).
pub const DEFAULT_TURN_TTL_SECS: u64 = 43_200;
/// Maximum clamped TURN credential TTL in seconds (24 hours).
pub const MAX_TURN_TTL_SECS: u64 = 86_400;
/// Default per-allocation TURN bandwidth cap in bits/sec (3 Mbps).
pub const DEFAULT_TURN_MAX_BPS: u64 = 3_000_000;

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

/// Ephemeral `coturn` STUN/TURN-TLS HMAC-SHA1 credential configuration (`US-018`, `US-037`).
#[derive(Clone, PartialEq, Eq)]
pub struct TurnServerConfig {
    /// Shared HMAC secret (`TURN_SHARED_SECRET` / alias `TURN_AUTH_SECRET`).
    pub shared_secret: Option<Redacted<String>>,
    /// Public TURN hostname (`TURN_DOMAIN`, fallback `TURN_HOST`, default `"turn.localhost"`).
    pub domain: String,
    /// TURN authentication realm (`TURN_REALM`, default `"turn.localhost"`).
    pub realm: String,
    /// Ephemeral credential TTL in seconds (`TURN_TTL_SECS` / `TURN_CREDENTIAL_TTL_SECS`,
    /// default `43_200`, clamped `3_600..=86_400`).
    pub ttl_secs: u64,
    /// Per-allocation TURN bandwidth cap in bits/sec (`TURN_MAX_BPS`, default `3_000_000`).
    pub max_bps: u64,
}

impl Default for TurnServerConfig {
    fn default() -> Self {
        Self {
            shared_secret: None,
            domain: DEFAULT_TURN_DOMAIN.to_owned(),
            realm: DEFAULT_TURN_REALM.to_owned(),
            ttl_secs: DEFAULT_TURN_TTL_SECS,
            max_bps: DEFAULT_TURN_MAX_BPS,
        }
    }
}

impl fmt::Debug for TurnServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnServerConfig")
            .field("shared_secret", &self.shared_secret)
            .field("domain", &self.domain)
            .field("realm", &self.realm)
            .field("ttl_secs", &self.ttl_secs)
            .field("max_bps", &self.max_bps)
            .finish()
    }
}

impl TurnServerConfig {
    /// Loads TURN configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        Self::from_lookup(&optional_env)
    }

    /// Loads TURN configuration using an injectable environment lookup closure.
    pub fn from_lookup<F>(lookup: &F) -> Result<Self, AppError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let shared_secret =
            first_lookup(lookup, &["TURN_SHARED_SECRET", "TURN_AUTH_SECRET"]).map(Redacted::new);
        let domain = first_lookup(lookup, &["TURN_DOMAIN", "TURN_HOST"])
            .unwrap_or_else(|| DEFAULT_TURN_DOMAIN.to_owned());
        let realm = lookup("TURN_REALM").unwrap_or_else(|| DEFAULT_TURN_REALM.to_owned());
        let ttl_secs = parse_first_lookup(
            lookup,
            &["TURN_TTL_SECS", "TURN_CREDENTIAL_TTL_SECS"],
            DEFAULT_TURN_TTL_SECS,
        )?
        .clamp(MIN_TURN_TTL_SECS, MAX_TURN_TTL_SECS);
        let max_bps = parse_lookup(lookup, "TURN_MAX_BPS", DEFAULT_TURN_MAX_BPS)?;

        Ok(Self {
            shared_secret,
            domain,
            realm,
            ttl_secs,
            max_bps,
        })
    }
}

/// Zero-PII `APNs` `PushKit`/Alert and `FCM` High-Priority push dispatch config (`US-021`, `US-022`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PushDispatchConfig {
    /// Optional `APNs` HTTP/2 endpoint override (`APNS_PUSH_ENDPOINT`).
    pub apns_push_endpoint: Option<String>,
    /// `APNs` `VoIP` `PushKit` topic (`APNS_VOIP_TOPIC`).
    pub apns_voip_topic: Option<String>,
    /// Apple `APNs` signing key identifier (`APNS_KEY_ID`).
    pub apns_key_id: Option<String>,
    /// Apple Developer Team ID (`APNS_TEAM_ID`).
    pub apns_team_id: Option<String>,
    /// iOS/macOS App Bundle ID (`APNS_BUNDLE_ID`).
    pub apns_bundle_id: Option<String>,
    /// Apple `APNs` ES256 private key PEM (`APNS_PRIVATE_KEY_PEM`).
    pub apns_private_key_pem: Option<Redacted<String>>,
    /// Targets Apple `APNs` sandbox environment when `true` (`APNS_USE_SANDBOX`).
    pub apns_use_sandbox: bool,
    /// Optional `FCM` HTTP v1 endpoint override (`FCM_PUSH_ENDPOINT`).
    pub fcm_push_endpoint: Option<String>,
    /// Firebase Cloud Messaging project ID (`FCM_PROJECT_ID`).
    pub fcm_project_id: Option<String>,
    /// Firebase service account JSON credentials (`FCM_SERVICE_ACCOUNT_JSON`).
    pub fcm_service_account_json: Option<Redacted<String>>,
    /// Optional bearer token for push relay / test harness (`PUSH_AUTH_BEARER`).
    pub push_auth_bearer: Option<Redacted<String>>,
}

impl fmt::Debug for PushDispatchConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PushDispatchConfig")
            .field("apns_push_endpoint", &self.apns_push_endpoint)
            .field("apns_voip_topic", &self.apns_voip_topic)
            .field("apns_key_id", &self.apns_key_id)
            .field("apns_team_id", &self.apns_team_id)
            .field("apns_bundle_id", &self.apns_bundle_id)
            .field("apns_private_key_pem", &self.apns_private_key_pem)
            .field("apns_use_sandbox", &self.apns_use_sandbox)
            .field("fcm_push_endpoint", &self.fcm_push_endpoint)
            .field("fcm_project_id", &self.fcm_project_id)
            .field("fcm_service_account_json", &self.fcm_service_account_json)
            .field("push_auth_bearer", &self.push_auth_bearer)
            .finish()
    }
}

impl PushDispatchConfig {
    /// Loads push dispatch configuration from process environment variables.
    #[must_use]
    pub fn from_env() -> Self {
        Self::from_lookup(&optional_env)
    }

    /// Loads push dispatch configuration using an injectable environment lookup closure.
    #[must_use]
    pub fn from_lookup<F>(lookup: &F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        Self {
            apns_push_endpoint: lookup("APNS_PUSH_ENDPOINT"),
            apns_voip_topic: lookup("APNS_VOIP_TOPIC"),
            apns_key_id: lookup("APNS_KEY_ID"),
            apns_team_id: lookup("APNS_TEAM_ID"),
            apns_bundle_id: lookup("APNS_BUNDLE_ID"),
            apns_private_key_pem: lookup("APNS_PRIVATE_KEY_PEM").map(Redacted::new),
            apns_use_sandbox: parse_bool_lookup(lookup, "APNS_USE_SANDBOX", false),
            fcm_push_endpoint: lookup("FCM_PUSH_ENDPOINT"),
            fcm_project_id: lookup("FCM_PROJECT_ID"),
            fcm_service_account_json: lookup("FCM_SERVICE_ACCOUNT_JSON").map(Redacted::new),
            push_auth_bearer: lookup("PUSH_AUTH_BEARER").map(Redacted::new),
        }
    }
}

const fn default_max_calls_per_min() -> u32 {
    DEFAULT_MAX_CALLS_PER_MIN
}

/// Reads a trimmed, non-empty process environment variable.
#[must_use]
pub fn optional_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// Reads a required variable via `lookup`, returning `AppError::InvalidInput` if missing.
pub fn required_lookup<F>(lookup: &F, name: &str) -> Result<String, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    lookup(name).ok_or_else(|| AppError::InvalidInput {
        message: format!("missing required environment variable {name}"),
    })
}

/// Parses a single optional variable via `lookup`, returning `default` when absent.
pub fn parse_lookup<T, F>(lookup: &F, name: &str, default: T) -> Result<T, AppError>
where
    T: FromStr,
    F: Fn(&str) -> Option<String>,
{
    parse_first_lookup(lookup, &[name], default)
}

/// Parses the first present variable in `names` via `lookup`, returning `default` if none exist.
pub fn parse_first_lookup<T, F>(lookup: &F, names: &[&str], default: T) -> Result<T, AppError>
where
    T: FromStr,
    F: Fn(&str) -> Option<String>,
{
    for &name in names {
        if let Some(raw) = lookup(name) {
            return raw.parse::<T>().map_err(|_| AppError::InvalidInput {
                message: format!("invalid value in {name}"),
            });
        }
    }
    Ok(default)
}

/// Parses a boolean variable via `lookup` (`1/true/yes/on` vs `0/false/no/off`).
#[must_use]
pub fn parse_bool_lookup<F>(lookup: &F, name: &str, default: bool) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    let Some(raw) = lookup(name) else {
        return default;
    };
    match raw.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => default,
    }
}

fn first_lookup<F>(lookup: &F, names: &[&str]) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    for &name in names {
        if let Some(value) = lookup(name) {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;

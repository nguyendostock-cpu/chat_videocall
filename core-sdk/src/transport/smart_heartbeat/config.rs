//! `WeChat` Mars Smart Heartbeat configuration constants and public status types (`US-045`).

use std::time::Duration;

use crate::transport::ws_client::adaptive_heartbeat::{
    ADAPTIVE_MAX_PONG_TIMEOUT_SECS, BACKGROUND_GRACE_DEFAULT_SECS, BACKGROUND_GRACE_MAX_SECS,
    BACKGROUND_GRACE_MIN_SECS,
};

/// Safe fallback heartbeat interval after network profile switch or probe failure (`30 s`).
pub const MARS_SAFE_FALLBACK_SECS: u64 = 30;
/// Initial foreground learning probe cadence (`45 s`).
pub const MARS_INITIAL_PROBE_SECS: u64 = 45;
/// Maximum learned NAT keepalive cadence (`300 s`).
pub const MARS_MAX_INTERVAL_SECS: u64 = 300;
/// Maximum distinct `network_profile_key` entries retained in memory (bounded cache).
pub const MARS_MAX_TRACKED_PROFILES: usize = 32;

/// Configuration for [`super::SmartHeartbeatEngine`] and [`super::SmartHeartbeatTracker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmartHeartbeatConfig {
    pub safe_fallback_interval: Duration,
    pub initial_probe_interval: Duration,
    pub max_interval: Duration,
    pub probe_step: Duration,
    pub pong_timeout: Duration,
    pub background_grace_period: Duration,
    pub successes_per_step: u32,
}

impl Default for SmartHeartbeatConfig {
    fn default() -> Self {
        Self {
            safe_fallback_interval: Duration::from_secs(MARS_SAFE_FALLBACK_SECS),
            initial_probe_interval: Duration::from_secs(MARS_INITIAL_PROBE_SECS),
            max_interval: Duration::from_secs(MARS_MAX_INTERVAL_SECS),
            probe_step: Duration::from_secs(30),
            pong_timeout: Duration::from_secs(ADAPTIVE_MAX_PONG_TIMEOUT_SECS),
            background_grace_period: Duration::from_secs(BACKGROUND_GRACE_DEFAULT_SECS),
            successes_per_step: 1,
        }
    }
}

impl SmartHeartbeatConfig {
    /// Returns a production-clamped configuration (`30s` safe fallback, `45s..=300s` probe range,
    /// `<= 5s` pong timeout, `15..=30s` background grace).
    #[must_use]
    pub fn normalized(self) -> Self {
        let safe = self.safe_fallback_interval.clamp(
            Duration::from_secs(MARS_SAFE_FALLBACK_SECS),
            Duration::from_secs(MARS_INITIAL_PROBE_SECS),
        );
        let initial = self.initial_probe_interval.clamp(
            Duration::from_secs(MARS_INITIAL_PROBE_SECS),
            Duration::from_secs(MARS_MAX_INTERVAL_SECS),
        );
        let max_iv = self
            .max_interval
            .clamp(initial, Duration::from_secs(MARS_MAX_INTERVAL_SECS));
        let pong = self.pong_timeout.clamp(
            Duration::from_millis(500),
            Duration::from_secs(ADAPTIVE_MAX_PONG_TIMEOUT_SECS),
        );
        let bg = self.background_grace_period.clamp(
            Duration::from_secs(BACKGROUND_GRACE_MIN_SECS),
            Duration::from_secs(BACKGROUND_GRACE_MAX_SECS),
        );
        Self {
            safe_fallback_interval: safe,
            initial_probe_interval: initial,
            max_interval: max_iv,
            probe_step: self.probe_step.max(Duration::from_secs(5)),
            pong_timeout: pong,
            background_grace_period: bg,
            successes_per_step: self.successes_per_step.max(1),
        }
    }

    /// Unclamped constructor for fast deterministic tests.
    #[must_use]
    pub fn with_custom_durations(
        safe_fallback_interval: Duration,
        initial_probe_interval: Duration,
        max_interval: Duration,
        probe_step: Duration,
        pong_timeout: Duration,
        background_grace_period: Duration,
    ) -> Self {
        let safe = safe_fallback_interval.max(Duration::from_millis(5));
        let initial = initial_probe_interval.max(safe);
        let max_iv = max_interval.max(initial);
        Self {
            safe_fallback_interval: safe,
            initial_probe_interval: initial,
            max_interval: max_iv,
            probe_step: probe_step.max(Duration::from_millis(5)),
            pong_timeout: pong_timeout.max(Duration::from_millis(5)),
            background_grace_period: background_grace_period.max(Duration::from_millis(5)),
            successes_per_step: 1,
        }
    }
}

/// Learning phase of Mars Smart Heartbeat on the active network profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartHeartbeatPhase {
    Learning,
    Stable,
    SafeRecovery,
}

/// Snapshot of learned cadence state for a single `network_profile_key`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileHeartbeatSnapshot {
    pub profile_key: String,
    pub phase: SmartHeartbeatPhase,
    pub current_interval: Duration,
    pub last_stable_interval: Option<Duration>,
    pub failed_ceiling: Option<Duration>,
    pub consecutive_successes: u32,
    pub probe_failures: u32,
}

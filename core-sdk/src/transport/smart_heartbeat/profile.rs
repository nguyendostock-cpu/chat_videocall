//! Per-`network_profile_key` learning state and cross-reconnect [`SmartHeartbeatTracker`].

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use super::config::{
    MARS_INITIAL_PROBE_SECS, MARS_MAX_INTERVAL_SECS, MARS_MAX_TRACKED_PROFILES,
    MARS_SAFE_FALLBACK_SECS, ProfileHeartbeatSnapshot, SmartHeartbeatConfig, SmartHeartbeatPhase,
};

/// Ascending `WeChat` Mars probe ladder (`45s -> 75s -> 105s -> 150s -> 210s -> 270s -> 300s`).
const MARS_PROBE_LADDER_SECS: [u64; 7] = [45, 75, 105, 150, 210, 270, 300];
const DEFAULT_PROFILE_KEY: &str = "default";

#[derive(Debug, Clone)]
pub(super) struct ProfileState {
    pub(super) phase: SmartHeartbeatPhase,
    pub(super) current_interval: Duration,
    pub(super) last_stable_interval: Option<Duration>,
    pub(super) failed_ceiling: Option<Duration>,
    pub(super) consecutive_successes: u32,
    pub(super) probe_failures: u32,
    pub(super) last_used_seq: u64,
}

impl ProfileState {
    pub(super) const fn new_initial(config: SmartHeartbeatConfig, seq: u64) -> Self {
        Self {
            phase: SmartHeartbeatPhase::Learning,
            current_interval: config.initial_probe_interval,
            last_stable_interval: None,
            failed_ceiling: None,
            consecutive_successes: 0,
            probe_failures: 0,
            last_used_seq: seq,
        }
    }

    pub(super) const fn new_safe_recovery(config: SmartHeartbeatConfig, seq: u64) -> Self {
        Self {
            phase: SmartHeartbeatPhase::SafeRecovery,
            current_interval: config.safe_fallback_interval,
            last_stable_interval: None,
            failed_ceiling: None,
            consecutive_successes: 0,
            probe_failures: 0,
            last_used_seq: seq,
        }
    }

    pub(super) fn record_success(&mut self, config: SmartHeartbeatConfig) -> Duration {
        self.last_stable_interval = Some(
            self.last_stable_interval
                .map_or(self.current_interval, |prev| {
                    prev.max(self.current_interval)
                }),
        );
        self.consecutive_successes = self.consecutive_successes.saturating_add(1);
        if self.consecutive_successes < config.successes_per_step {
            return self.current_interval;
        }
        self.consecutive_successes = 0;

        let candidate = next_probe_interval(self.current_interval, config);
        if let Some(ceiling) = self.failed_ceiling
            && candidate >= ceiling
        {
            self.phase = SmartHeartbeatPhase::Stable;
            return self.current_interval;
        }
        if candidate <= self.current_interval {
            self.phase = SmartHeartbeatPhase::Stable;
            return self.current_interval;
        }

        self.current_interval = candidate;
        self.phase = if self.current_interval >= config.max_interval {
            SmartHeartbeatPhase::Stable
        } else {
            SmartHeartbeatPhase::Learning
        };
        self.current_interval
    }

    pub(super) fn record_failure(&mut self, config: SmartHeartbeatConfig) -> Duration {
        let failed_at = self.current_interval;
        if failed_at > config.safe_fallback_interval {
            self.failed_ceiling = Some(
                self.failed_ceiling
                    .map_or(failed_at, |prev| prev.min(failed_at)),
            );
        }
        self.current_interval = config.safe_fallback_interval;
        self.consecutive_successes = 0;
        self.probe_failures = self.probe_failures.saturating_add(1);
        self.phase = SmartHeartbeatPhase::SafeRecovery;
        self.current_interval
    }

    pub(super) fn snapshot(&self, profile_key: &str) -> ProfileHeartbeatSnapshot {
        ProfileHeartbeatSnapshot {
            profile_key: profile_key.to_owned(),
            phase: self.phase,
            current_interval: self.current_interval,
            last_stable_interval: self.last_stable_interval,
            failed_ceiling: self.failed_ceiling,
            consecutive_successes: self.consecutive_successes,
            probe_failures: self.probe_failures,
        }
    }
}

#[derive(Debug)]
struct TrackerInner {
    config: SmartHeartbeatConfig,
    active_profile: String,
    profiles: HashMap<String, ProfileState>,
    usage_seq: u64,
}

impl TrackerInner {
    fn active_mut(&mut self) -> &mut ProfileState {
        let seq = self.next_seq();
        let cfg = self.config;
        let key = self.active_profile.clone();
        self.evict_if_full(&key);
        let entry = self
            .profiles
            .entry(key)
            .or_insert_with(|| ProfileState::new_initial(cfg, seq));
        entry.last_used_seq = seq;
        entry
    }

    const fn next_seq(&mut self) -> u64 {
        self.usage_seq = self.usage_seq.saturating_add(1);
        self.usage_seq
    }

    fn evict_if_full(&mut self, incoming_key: &str) {
        if self.profiles.contains_key(incoming_key)
            || self.profiles.len() < MARS_MAX_TRACKED_PROFILES
        {
            return;
        }
        if let Some(oldest_key) = self
            .profiles
            .iter()
            .min_by_key(|(_, st)| st.last_used_seq)
            .map(|(k, _)| k.clone())
        {
            self.profiles.remove(&oldest_key);
        }
    }
}

/// Thread-safe cross-reconnect `WeChat` Mars Smart Heartbeat tracker keyed by `network_profile_key`.
#[derive(Debug)]
pub struct SmartHeartbeatTracker {
    inner: Mutex<TrackerInner>,
}

impl SmartHeartbeatTracker {
    /// Creates a new tracker initialized on `initial_profile_key` at `initial_probe_interval` (`45s`).
    #[must_use]
    pub fn new(config: SmartHeartbeatConfig, initial_profile_key: &str) -> Self {
        let key = normalize_profile_key(initial_profile_key);
        let mut profiles = HashMap::new();
        profiles.insert(key.clone(), ProfileState::new_initial(config, 1));
        Self {
            inner: Mutex::new(TrackerInner {
                config,
                active_profile: key,
                profiles,
                usage_seq: 1,
            }),
        }
    }

    /// Returns the currently active heartbeat interval.
    #[must_use]
    pub fn current_interval(&self) -> Duration {
        self.inner.lock().map_or_else(
            |_| Duration::from_secs(MARS_SAFE_FALLBACK_SECS),
            |g| {
                g.profiles
                    .get(&g.active_profile)
                    .map_or(g.config.initial_probe_interval, |p| p.current_interval)
            },
        )
    }

    /// Returns a snapshot of the active network profile's learning state.
    #[must_use]
    pub fn active_snapshot(&self) -> ProfileHeartbeatSnapshot {
        self.inner.lock().map_or_else(
            |_| {
                default_fallback_snapshot(
                    DEFAULT_PROFILE_KEY,
                    Duration::from_secs(MARS_SAFE_FALLBACK_SECS),
                )
            },
            |g| {
                g.profiles.get(&g.active_profile).map_or_else(
                    || {
                        default_fallback_snapshot(
                            &g.active_profile,
                            g.config.initial_probe_interval,
                        )
                    },
                    |p| p.snapshot(&g.active_profile),
                )
            },
        )
    }

    /// Returns the number of tracked network profiles (bounded to `<= 32`).
    #[must_use]
    pub fn tracked_profile_count(&self) -> usize {
        self.inner.lock().map_or(0, |g| g.profiles.len())
    }

    /// Records a successful keepalive probe (`Pong`) and steps up the interval toward `300s`.
    pub fn record_probe_success(&self) -> Duration {
        let Ok(mut guard) = self.inner.lock() else {
            return Duration::from_secs(MARS_SAFE_FALLBACK_SECS);
        };
        let cfg = guard.config;
        guard.active_mut().record_success(cfg)
    }

    /// Records a probe timeout (`<= 5s`) and immediately drops to safe `30s` recovery cadence.
    pub fn record_probe_failure(&self) -> Duration {
        let Ok(mut guard) = self.inner.lock() else {
            return Duration::from_secs(MARS_SAFE_FALLBACK_SECS);
        };
        let cfg = guard.config;
        guard.active_mut().record_failure(cfg)
    }

    /// Handles a network handover to `new_profile_key`: immediately drops to safe `30s` and
    /// resets learning state so stale NAT timings from the previous network are never reused.
    pub fn on_network_profile_changed(&self, new_profile_key: &str) -> Duration {
        let Ok(mut guard) = self.inner.lock() else {
            return Duration::from_secs(MARS_SAFE_FALLBACK_SECS);
        };
        let next_key = normalize_profile_key(new_profile_key);
        if next_key == guard.active_profile {
            return guard
                .profiles
                .get(&next_key)
                .map_or(guard.config.safe_fallback_interval, |p| p.current_interval);
        }
        let seq = guard.next_seq();
        let cfg = guard.config;
        guard.evict_if_full(&next_key);
        guard.active_profile.clone_from(&next_key);
        guard
            .profiles
            .insert(next_key, ProfileState::new_safe_recovery(cfg, seq));
        cfg.safe_fallback_interval
    }
}

pub(super) fn normalize_profile_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        DEFAULT_PROFILE_KEY.to_owned()
    } else {
        trimmed.chars().take(64).collect()
    }
}

fn next_probe_interval(current: Duration, config: SmartHeartbeatConfig) -> Duration {
    if current < config.initial_probe_interval {
        return config.initial_probe_interval.min(config.max_interval);
    }
    if current >= config.max_interval {
        return config.max_interval;
    }
    if config.initial_probe_interval >= Duration::from_secs(MARS_INITIAL_PROBE_SECS)
        && config.max_interval <= Duration::from_secs(MARS_MAX_INTERVAL_SECS)
    {
        let cur_secs = current.as_secs();
        for &step_secs in &MARS_PROBE_LADDER_SECS {
            if step_secs > cur_secs {
                return Duration::from_secs(step_secs).min(config.max_interval);
            }
        }
        return config.max_interval;
    }
    current
        .saturating_add(config.probe_step)
        .min(config.max_interval)
}

fn default_fallback_snapshot(profile_key: &str, interval: Duration) -> ProfileHeartbeatSnapshot {
    ProfileHeartbeatSnapshot {
        profile_key: profile_key.to_owned(),
        phase: SmartHeartbeatPhase::SafeRecovery,
        current_interval: interval,
        last_stable_interval: None,
        failed_ceiling: None,
        consecutive_successes: 0,
        probe_failures: 0,
    }
}

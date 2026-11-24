//! Pure, clock-injected `WeChat` Mars Smart Heartbeat FSM (`US-045` AC#2–#3).

use std::time::Duration;

use crate::transport::ws_client::adaptive_heartbeat::WsLifecycleState;

use super::config::{ProfileHeartbeatSnapshot, SmartHeartbeatConfig};
use super::profile::{ProfileState, normalize_profile_key};

/// Deterministic action emitted by [`SmartHeartbeatEngine::poll`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartHeartbeatAction {
    WaitUntil { deadline_ms: u64 },
    SendPing { seq: u64 },
    ProbeFailedTimeout { next_interval: Duration },
    ShutdownBackground,
}

/// Pure, clock-injected `WeChat` Mars Smart Heartbeat FSM for a single QUIC/WSS session (`US-045`).
#[derive(Debug, Clone)]
pub struct SmartHeartbeatEngine {
    config: SmartHeartbeatConfig,
    profile_key: String,
    profile_state: ProfileState,
    last_activity_ms: u64,
    awaiting_pong_since_ms: Option<u64>,
    lifecycle: WsLifecycleState,
    has_active_call: bool,
    background_shutdown_at_ms: Option<u64>,
    ping_seq: u64,
}

impl SmartHeartbeatEngine {
    /// Creates an engine starting in `Foreground` on `profile_key` at timestamp `now_ms`.
    #[must_use]
    pub fn new(
        initial_interval: Duration,
        config: SmartHeartbeatConfig,
        profile_key: &str,
        now_ms: u64,
    ) -> Self {
        let mut state = ProfileState::new_initial(config, 1);
        state.current_interval = initial_interval.clamp(
            config.safe_fallback_interval,
            config.max_interval.max(config.safe_fallback_interval),
        );
        Self {
            config,
            profile_key: normalize_profile_key(profile_key),
            profile_state: state,
            last_activity_ms: now_ms,
            awaiting_pong_since_ms: None,
            lifecycle: WsLifecycleState::Foreground,
            has_active_call: false,
            background_shutdown_at_ms: None,
            ping_seq: 0,
        }
    }

    /// Returns the active heartbeat interval.
    #[must_use]
    pub const fn current_interval(&self) -> Duration {
        self.profile_state.current_interval
    }

    /// Returns a snapshot of the current profile's Mars learning state.
    #[must_use]
    pub fn snapshot(&self) -> ProfileHeartbeatSnapshot {
        self.profile_state.snapshot(&self.profile_key)
    }

    /// Ping piggybacking: sending a real frame resets the idle ping timer.
    pub const fn on_data_sent(&mut self, now_ms: u64) {
        self.last_activity_ms = now_ms;
    }

    /// Ping piggybacking: receiving real traffic proves liveness without changing probe cadence.
    pub const fn on_data_received(&mut self, now_ms: u64) {
        self.last_activity_ms = now_ms;
        self.awaiting_pong_since_ms = None;
    }

    /// Receiving a `Pong` confirms the current interval survived NAT and advances Mars learning.
    pub fn on_pong_received(&mut self, now_ms: u64) -> Duration {
        self.last_activity_ms = now_ms;
        self.awaiting_pong_since_ms = None;
        self.profile_state.record_success(self.config)
    }

    /// Switches network profile: immediately drops cadence to safe `30s` and resets learning.
    pub fn on_network_profile_changed(&mut self, new_profile_key: &str, now_ms: u64) -> Duration {
        let next_key = normalize_profile_key(new_profile_key);
        if next_key == self.profile_key {
            return self.profile_state.current_interval;
        }
        self.profile_key = next_key;
        self.profile_state = ProfileState::new_safe_recovery(self.config, 1);
        self.last_activity_ms = now_ms;
        self.awaiting_pong_since_ms = None;
        self.profile_state.current_interval
    }

    /// Updates Foreground/Background lifecycle with active-call guard (`US-024`, `US-045`).
    pub fn set_lifecycle(&mut self, state: WsLifecycleState, has_active_call: bool, now_ms: u64) {
        self.lifecycle = state;
        self.has_active_call = has_active_call;
        if state == WsLifecycleState::Background && !has_active_call {
            let grace_ms = duration_ms(self.config.background_grace_period);
            let _ = self
                .background_shutdown_at_ms
                .get_or_insert(now_ms.saturating_add(grace_ms));
        } else {
            self.background_shutdown_at_ms = None;
        }
    }

    /// Computes the next timer wakeup deadline relative to session start.
    #[must_use]
    pub fn next_deadline_ms(&self) -> u64 {
        let ping_or_pong_dl = match self.awaiting_pong_since_ms {
            Some(sent_at) => sent_at.saturating_add(duration_ms(self.config.pong_timeout)),
            None => self
                .last_activity_ms
                .saturating_add(duration_ms(self.profile_state.current_interval)),
        };
        match self.background_shutdown_at_ms {
            Some(bg_dl) => bg_dl.min(ping_or_pong_dl),
            None => ping_or_pong_dl,
        }
    }

    /// Evaluates deadlines at `now_ms` and emits the next [`SmartHeartbeatAction`].
    pub fn poll(&mut self, now_ms: u64) -> SmartHeartbeatAction {
        if let Some(bg_dl) = self.background_shutdown_at_ms
            && now_ms >= bg_dl
        {
            return SmartHeartbeatAction::ShutdownBackground;
        }

        let pong_ms = duration_ms(self.config.pong_timeout);
        if let Some(sent_at) = self.awaiting_pong_since_ms {
            if now_ms.saturating_sub(sent_at) >= pong_ms {
                self.awaiting_pong_since_ms = None;
                let next_interval = self.profile_state.record_failure(self.config);
                return SmartHeartbeatAction::ProbeFailedTimeout { next_interval };
            }
            return SmartHeartbeatAction::WaitUntil {
                deadline_ms: self.next_deadline_ms(),
            };
        }

        let interval_ms = duration_ms(self.profile_state.current_interval);
        if now_ms.saturating_sub(self.last_activity_ms) >= interval_ms {
            self.awaiting_pong_since_ms = Some(now_ms);
            self.ping_seq = self.ping_seq.wrapping_add(1);
            return SmartHeartbeatAction::SendPing { seq: self.ping_seq };
        }

        SmartHeartbeatAction::WaitUntil {
            deadline_ms: self.next_deadline_ms(),
        }
    }
}

fn duration_ms(dur: Duration) -> u64 {
    u64::try_from(dur.as_millis()).unwrap_or(u64::MAX)
}

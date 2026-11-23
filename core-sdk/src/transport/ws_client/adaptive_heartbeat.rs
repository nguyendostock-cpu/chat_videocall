//! Adaptive WebSocket Heartbeat state machine (`US-024`):
//! - Foreground cadence `30..=60s` (default `45s`) with **Ping piggybacking** (resets idle timer
//!   on every real outbound or inbound data frame).
//! - **Early NAT cut** detection (`<= 5s` pong timeout) triggers immediate reconnect and
//!   **adaptive step-down** (`45s -> 30s -> 20s -> 15s`, floor `15s`, reset on network change).
//! - **Background zero-timer shutdown**: when `WsLifecycleState::Background` is active without an
//!   ongoing call, cleanly closes WS after `15..=30s` grace so 0 network frames and 0 timers remain.

use std::sync::Mutex;
use std::time::Duration;

/// Minimum Foreground adaptive heartbeat cadence (`30 s`, `US-024`).
pub const ADAPTIVE_FOREGROUND_MIN_SECS: u64 = 30;
/// Default Foreground adaptive heartbeat cadence (`45 s`, `US-024`).
pub const ADAPTIVE_FOREGROUND_DEFAULT_SECS: u64 = 45;
/// Maximum Foreground adaptive heartbeat cadence (`60 s`, `US-024`).
pub const ADAPTIVE_FOREGROUND_MAX_SECS: u64 = 60;
/// Minimum floor after adaptive step-down on early NAT cut (`15 s`, `US-024`).
pub const ADAPTIVE_MIN_STEP_DOWN_SECS: u64 = 15;
/// Maximum early NAT cut pong timeout (`5 s`, `US-024`).
pub const ADAPTIVE_MAX_PONG_TIMEOUT_SECS: u64 = 5;
/// Minimum background idle shutdown grace period (`15 s`, `US-024`).
pub const BACKGROUND_GRACE_MIN_SECS: u64 = 15;
/// Default background idle shutdown grace period (`20 s`, `US-024`).
pub const BACKGROUND_GRACE_DEFAULT_SECS: u64 = 20;
/// Maximum background idle shutdown grace period (`30 s`, `US-024`).
pub const BACKGROUND_GRACE_MAX_SECS: u64 = 30;

/// Step-down cadence ladder (`60s -> 45s -> 30s -> 20s -> 15s`).
const STEP_DOWN_LADDER_SECS: [u64; 5] = [60, 45, 30, 20, 15];

/// Host OS lifecycle mode fed into the WebSocket Adaptive Heartbeat controller (`US-024`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WsLifecycleState {
    Foreground,
    Background,
}

/// Configuration for [`AdaptiveHeartbeatEngine`] (`US-024`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveHeartbeatConfig {
    pub foreground_interval: Duration,
    pub min_step_down_interval: Duration,
    pub pong_timeout: Duration,
    pub background_grace_period: Duration,
}

impl Default for AdaptiveHeartbeatConfig {
    fn default() -> Self {
        Self {
            foreground_interval: Duration::from_secs(ADAPTIVE_FOREGROUND_DEFAULT_SECS),
            min_step_down_interval: Duration::from_secs(ADAPTIVE_MIN_STEP_DOWN_SECS),
            pong_timeout: Duration::from_secs(ADAPTIVE_MAX_PONG_TIMEOUT_SECS),
            background_grace_period: Duration::from_secs(BACKGROUND_GRACE_DEFAULT_SECS),
        }
    }
}

impl AdaptiveHeartbeatConfig {
    /// Builds a normalized production config from `ServerHello.heartbeat_interval_secs`,
    /// clamped into the Foreground `30..=60s` range (`45s` when server sends `0`).
    #[must_use]
    pub fn from_server_hello_secs(raw_secs: u32) -> Self {
        let fg_secs = if raw_secs == 0 {
            ADAPTIVE_FOREGROUND_DEFAULT_SECS
        } else {
            u64::from(raw_secs).clamp(ADAPTIVE_FOREGROUND_MIN_SECS, ADAPTIVE_FOREGROUND_MAX_SECS)
        };
        Self {
            foreground_interval: Duration::from_secs(fg_secs),
            ..Self::default()
        }
    }

    /// Returns a clamped production configuration (`30..=60s` foreground, `<= 5s` pong timeout,
    /// `15..=30s` background grace, `>= 15s` step-down floor).
    #[must_use]
    pub fn normalized(self) -> Self {
        let fg = self.foreground_interval.clamp(
            Duration::from_secs(ADAPTIVE_FOREGROUND_MIN_SECS),
            Duration::from_secs(ADAPTIVE_FOREGROUND_MAX_SECS),
        );
        let floor = self
            .min_step_down_interval
            .clamp(Duration::from_secs(ADAPTIVE_MIN_STEP_DOWN_SECS), fg);
        let pong = self.pong_timeout.clamp(
            Duration::from_millis(500),
            Duration::from_secs(ADAPTIVE_MAX_PONG_TIMEOUT_SECS),
        );
        let bg = self.background_grace_period.clamp(
            Duration::from_secs(BACKGROUND_GRACE_MIN_SECS),
            Duration::from_secs(BACKGROUND_GRACE_MAX_SECS),
        );
        Self {
            foreground_interval: fg,
            min_step_down_interval: floor,
            pong_timeout: pong,
            background_grace_period: bg,
        }
    }

    /// Creates an unclamped configuration for fast deterministic unit and mock-server tests.
    #[must_use]
    pub fn with_custom_durations(
        foreground_interval: Duration,
        min_step_down_interval: Duration,
        pong_timeout: Duration,
        background_grace_period: Duration,
    ) -> Self {
        let fg = foreground_interval.max(Duration::from_millis(5));
        let floor = min_step_down_interval.clamp(Duration::from_millis(5), fg);
        Self {
            foreground_interval: fg,
            min_step_down_interval: floor,
            pong_timeout: pong_timeout.max(Duration::from_millis(5)),
            background_grace_period: background_grace_period.max(Duration::from_millis(5)),
        }
    }
}

/// Computes the next stepped-down heartbeat interval after an early NAT cut (`US-024`).
#[must_use]
pub fn compute_step_down_interval(current: Duration, min_floor: Duration) -> Duration {
    let floor = min_floor.max(Duration::from_millis(5));
    if current <= floor {
        return floor;
    }
    if current >= Duration::from_secs(ADAPTIVE_MIN_STEP_DOWN_SECS) {
        let cur_secs = current.as_secs();
        for &step in &STEP_DOWN_LADDER_SECS {
            if step < cur_secs {
                return Duration::from_secs(step).max(floor);
            }
        }
        return floor;
    }
    // Sub-second custom test intervals step down smoothly by 2/3 down to `floor`.
    let reduced_ms = (duration_to_u64_ms(current).saturating_mul(2)) / 3;
    Duration::from_millis(reduced_ms).max(floor)
}

#[derive(Debug, Clone, Copy)]
struct TrackerInner {
    baseline: Duration,
    current: Duration,
    min_floor: Duration,
    step_downs: u32,
}

/// Thread-safe tracker persisting adaptive step-down state across reconnects on the same network
/// and resetting cleanly when the OS switches networks (`US-024`).
#[derive(Debug)]
pub struct AdaptiveHeartbeatTracker {
    inner: Mutex<TrackerInner>,
}

impl AdaptiveHeartbeatTracker {
    /// Creates a tracker initialized to `baseline` with lower bound `min_floor`.
    #[must_use]
    pub fn new(baseline: Duration, min_floor: Duration) -> Self {
        let safe_base = baseline.max(Duration::from_millis(5));
        let safe_floor = min_floor.clamp(Duration::from_millis(5), safe_base);
        Self {
            inner: Mutex::new(TrackerInner {
                baseline: safe_base,
                current: safe_base,
                min_floor: safe_floor,
                step_downs: 0,
            }),
        }
    }

    /// Returns the currently active heartbeat interval.
    #[must_use]
    pub fn current_interval(&self) -> Duration {
        self.inner.lock().map_or_else(
            |_| Duration::from_secs(ADAPTIVE_FOREGROUND_DEFAULT_SECS),
            |g| g.current,
        )
    }

    /// Returns how many early NAT cut step-downs occurred on the current network session.
    #[must_use]
    pub fn step_down_count(&self) -> u32 {
        self.inner.lock().map_or(0, |g| g.step_downs)
    }

    /// Records an early NAT cut (`<= 5s` pong timeout) and steps down the heartbeat interval.
    pub fn record_early_nat_cut(&self) -> Duration {
        let Ok(mut guard) = self.inner.lock() else {
            return Duration::from_secs(ADAPTIVE_MIN_STEP_DOWN_SECS);
        };
        let next = compute_step_down_interval(guard.current, guard.min_floor);
        guard.current = next;
        guard.step_downs = guard.step_downs.saturating_add(1);
        next
    }

    /// Resets any stepped-down cadence back to the baseline Foreground interval on network handover.
    pub fn on_network_changed(&self) -> Duration {
        let Ok(mut guard) = self.inner.lock() else {
            return Duration::from_secs(ADAPTIVE_FOREGROUND_DEFAULT_SECS);
        };
        guard.current = guard.baseline;
        guard.step_downs = 0;
        guard.current
    }
}

/// Deterministic action emitted by [`AdaptiveHeartbeatEngine::poll`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatAction {
    /// Wait until `deadline_ms` (relative to session start) unless traffic or lifecycle events arrive.
    WaitUntil { deadline_ms: u64 },
    /// Idle period elapsed without piggybacked traffic: emit a keepalive Ping with `seq`.
    SendPing { seq: u64 },
    /// Pong did not arrive within `<= 5s`: early NAT cut detected, close & reconnect with `next_interval`.
    EarlyNatCutTimeout { next_interval: Duration },
    /// Background grace period elapsed with no active call: close WS and stop all timers.
    ShutdownBackground,
}

/// Pure, clock-injected Adaptive Heartbeat FSM for a single WebSocket session (`US-024`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdaptiveHeartbeatEngine {
    interval: Duration,
    min_floor: Duration,
    pong_timeout: Duration,
    background_grace: Duration,
    last_activity_ms: u64,
    awaiting_pong_since_ms: Option<u64>,
    lifecycle: WsLifecycleState,
    has_active_call: bool,
    background_shutdown_at_ms: Option<u64>,
    ping_seq: u64,
}

impl AdaptiveHeartbeatEngine {
    /// Creates an engine starting in `Foreground` with `initial_interval` at timestamp `now_ms`.
    #[must_use]
    pub const fn new(
        initial_interval: Duration,
        config: AdaptiveHeartbeatConfig,
        now_ms: u64,
    ) -> Self {
        Self {
            interval: initial_interval,
            min_floor: config.min_step_down_interval,
            pong_timeout: config.pong_timeout,
            background_grace: config.background_grace_period,
            last_activity_ms: now_ms,
            awaiting_pong_since_ms: None,
            lifecycle: WsLifecycleState::Foreground,
            has_active_call: false,
            background_shutdown_at_ms: None,
            ping_seq: 0,
        }
    }

    /// Returns the active heartbeat cadence for this session.
    #[must_use]
    pub const fn current_interval(&self) -> Duration {
        self.interval
    }

    /// Ping piggybacking: sending a real data frame resets the idle ping clock.
    pub const fn on_data_sent(&mut self, now_ms: u64) {
        self.last_activity_ms = now_ms;
    }

    /// Ping piggybacking: receiving any real data frame proves the link is alive and resets
    /// both the idle ping clock and any pending pong watchdog.
    pub const fn on_data_received(&mut self, now_ms: u64) {
        self.last_activity_ms = now_ms;
        self.awaiting_pong_since_ms = None;
    }

    /// Receiving a `Pong` clears the early NAT cut watchdog and resets the idle ping clock.
    pub const fn on_pong_received(&mut self, now_ms: u64) {
        self.last_activity_ms = now_ms;
        self.awaiting_pong_since_ms = None;
    }

    /// Updates app lifecycle and active-call guard (`US-024`).
    pub fn set_lifecycle(&mut self, state: WsLifecycleState, has_active_call: bool, now_ms: u64) {
        self.lifecycle = state;
        self.has_active_call = has_active_call;
        if state == WsLifecycleState::Background && !has_active_call {
            let grace_ms = duration_to_u64_ms(self.background_grace);
            let _ = self
                .background_shutdown_at_ms
                .get_or_insert(now_ms.saturating_add(grace_ms));
        } else {
            self.background_shutdown_at_ms = None;
        }
    }

    /// Returns the next timer deadline in milliseconds relative to session start.
    #[must_use]
    pub fn next_deadline_ms(&self) -> u64 {
        let ping_or_pong_dl = match self.awaiting_pong_since_ms {
            Some(sent_at) => sent_at.saturating_add(duration_to_u64_ms(self.pong_timeout)),
            None => self
                .last_activity_ms
                .saturating_add(duration_to_u64_ms(self.interval)),
        };
        match self.background_shutdown_at_ms {
            Some(bg_dl) => bg_dl.min(ping_or_pong_dl),
            None => ping_or_pong_dl,
        }
    }

    /// Evaluates deadlines at `now_ms` and emits the next [`HeartbeatAction`].
    pub fn poll(&mut self, now_ms: u64) -> HeartbeatAction {
        if let Some(bg_dl) = self.background_shutdown_at_ms
            && now_ms >= bg_dl
        {
            return HeartbeatAction::ShutdownBackground;
        }

        let pong_ms = duration_to_u64_ms(self.pong_timeout);
        if let Some(sent_at) = self.awaiting_pong_since_ms {
            if now_ms.saturating_sub(sent_at) >= pong_ms {
                self.awaiting_pong_since_ms = None;
                self.interval = compute_step_down_interval(self.interval, self.min_floor);
                return HeartbeatAction::EarlyNatCutTimeout {
                    next_interval: self.interval,
                };
            }
            return HeartbeatAction::WaitUntil {
                deadline_ms: self.next_deadline_ms(),
            };
        }

        let interval_ms = duration_to_u64_ms(self.interval);
        if now_ms.saturating_sub(self.last_activity_ms) >= interval_ms {
            self.awaiting_pong_since_ms = Some(now_ms);
            self.ping_seq = self.ping_seq.wrapping_add(1);
            return HeartbeatAction::SendPing { seq: self.ping_seq };
        }

        HeartbeatAction::WaitUntil {
            deadline_ms: self.next_deadline_ms(),
        }
    }
}

pub(super) fn duration_to_u64_ms(dur: Duration) -> u64 {
    u64::try_from(dur.as_millis()).unwrap_or(u64::MAX)
}

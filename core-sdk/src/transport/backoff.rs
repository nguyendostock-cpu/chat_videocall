//! Truncated exponential backoff (`500ms -> 30s`) with `±30%` full jitter (`WP-07`, `US-016`).

use std::time::Duration;

use rand::RngExt as _;

/// Initial reconnection backoff delay (`500 ms`).
pub const DEFAULT_INITIAL_BACKOFF: Duration = Duration::from_millis(500);

/// Maximum truncated reconnection backoff ceiling (`30 s`).
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Default symmetric jitter amplitude (`±30%`).
pub const DEFAULT_JITTER_RATIO: f64 = 0.30;

/// Configuration for [`ExponentialBackoff`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackoffConfig {
    /// Delay for attempt `0` before jitter (`500 ms` default).
    pub initial: Duration,
    /// Upper cap before jitter (`30 s` default).
    pub max: Duration,
    /// Jitter fraction in `[0.0, 0.99]` (`0.30` = `±30%`).
    pub jitter_ratio: f64,
}

impl Default for BackoffConfig {
    fn default() -> Self {
        Self {
            initial: DEFAULT_INITIAL_BACKOFF,
            max: DEFAULT_MAX_BACKOFF,
            jitter_ratio: DEFAULT_JITTER_RATIO,
        }
    }
}

/// Truncated Exponential Backoff (`500 ms -> 30 s`) with symmetric `±30%` jitter and instant
/// reset upon OS network recovery (`on_network_changed`).
#[derive(Debug, Clone)]
pub struct ExponentialBackoff {
    config: BackoffConfig,
    attempt: u32,
}

impl Default for ExponentialBackoff {
    fn default() -> Self {
        Self::new(BackoffConfig::default())
    }
}

impl ExponentialBackoff {
    /// Creates a new backoff state machine initialized at attempt `0`.
    #[must_use]
    pub fn new(config: BackoffConfig) -> Self {
        let initial = config.initial.max(Duration::from_millis(1));
        let max = config.max.max(initial);
        let jitter_ratio = if config.jitter_ratio.is_finite() {
            config.jitter_ratio.clamp(0.0, 0.99)
        } else {
            DEFAULT_JITTER_RATIO
        };
        Self {
            config: BackoffConfig {
                initial,
                max,
                jitter_ratio,
            },
            attempt: 0,
        }
    }

    /// Returns the active immutable configuration.
    #[must_use]
    pub const fn config(&self) -> BackoffConfig {
        self.config
    }

    /// Returns the current consecutive failure attempt counter (`0` when freshly reset).
    #[must_use]
    pub const fn attempt(&self) -> u32 {
        self.attempt
    }

    /// Computes the deterministic truncated exponential base delay for a given `attempt`.
    #[must_use]
    pub fn base_delay_for_attempt(&self, attempt: u32) -> Duration {
        let shift = attempt.min(30);
        let multiplier = 1_u32 << shift;
        let scaled = self.config.initial.saturating_mul(multiplier);
        scaled.min(self.config.max)
    }

    /// Computes the next backoff duration using random `±jitter_ratio` jitter and increments
    /// the attempt counter.
    #[must_use]
    pub fn next_delay(&mut self) -> Duration {
        let mut rng = rand::rng();
        let unit_sample: f64 = rng.random_range(0.0_f64..=1.0_f64);
        self.next_delay_with_sample(unit_sample)
    }

    /// Deterministic variant of [`Self::next_delay`] taking `unit_sample` in `[0.0, 1.0]`.
    ///
    /// - `0.0` produces `base * (1.0 - jitter_ratio)`
    /// - `0.5` produces `base`
    /// - `1.0` produces `base * (1.0 + jitter_ratio)`
    #[must_use]
    pub fn next_delay_with_sample(&mut self, unit_sample: f64) -> Duration {
        let base = self.base_delay_for_attempt(self.attempt);
        self.attempt = self.attempt.saturating_add(1);

        let sample = if unit_sample.is_finite() {
            unit_sample.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let signed = (sample * 2.0) - 1.0; // [-1.0, +1.0]
        let factor = (1.0 + signed * self.config.jitter_ratio).max(0.0);
        let jittered_secs = base.as_secs_f64() * factor;
        Duration::from_secs_f64(jittered_secs.max(0.001))
    }

    /// Resets the backoff counter back to attempt `0` (e.g. after successful reconnect).
    pub const fn reset(&mut self) {
        self.attempt = 0;
    }

    /// Handles OS connectivity transitions (`US-016`): resets backoff immediately when the
    /// network comes back online (or switches interfaces such as Wi-Fi <-> 5G).
    pub const fn on_network_changed(&mut self, is_online: bool) {
        if is_online {
            self.reset();
        }
    }
}

/// Computes a random reconnect delay in `[min_ms, max_ms]` for `ServerDraining` frames (`US-040`).
#[must_use]
pub fn compute_drain_reconnect_delay_ms(min_ms: u32, max_ms: u32) -> u64 {
    let mut rng = rand::rng();
    let sample: f64 = rng.random_range(0.0_f64..=1.0_f64);
    compute_drain_reconnect_delay_with_sample(min_ms, max_ms, sample)
}

/// Deterministic helper for `ServerDraining` reconnect jitter in `[min_ms, max_ms]`.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn compute_drain_reconnect_delay_with_sample(
    min_ms: u32,
    max_ms: u32,
    unit_sample: f64,
) -> u64 {
    let lo = u64::from(min_ms.min(max_ms));
    let hi = u64::from(min_ms.max(max_ms));
    let span = hi.saturating_sub(lo);
    if span == 0 {
        return lo;
    }
    let sample = if unit_sample.is_finite() {
        unit_sample.clamp(0.0, 1.0)
    } else {
        0.5
    };
    #[allow(clippy::cast_precision_loss)]
    let offset = ((span as f64) * sample).round() as u64;
    lo.saturating_add(offset.min(span))
}

#[cfg(test)]
#[path = "backoff_tests.rs"]
mod tests;

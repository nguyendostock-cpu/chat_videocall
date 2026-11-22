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
mod tests {
    use std::time::Duration;

    use super::{
        BackoffConfig, DEFAULT_INITIAL_BACKOFF, DEFAULT_MAX_BACKOFF, ExponentialBackoff,
        compute_drain_reconnect_delay_ms, compute_drain_reconnect_delay_with_sample,
    };

    #[test]
    fn backoff_progresses_exponentially_from_500ms_and_truncates_at_30s() {
        // Arrange
        let backoff = ExponentialBackoff::default();

        // Act
        let seq: Vec<Duration> = (0..10_u32)
            .map(|attempt| backoff.base_delay_for_attempt(attempt))
            .collect();

        // Assert
        assert_eq!(seq[0], DEFAULT_INITIAL_BACKOFF);
        assert_eq!(seq[1], Duration::from_secs(1));
        assert_eq!(seq[2], Duration::from_secs(2));
        assert_eq!(seq[3], Duration::from_secs(4));
        assert_eq!(seq[4], Duration::from_secs(8));
        assert_eq!(seq[5], Duration::from_secs(16));
        assert_eq!(seq[6], DEFAULT_MAX_BACKOFF);
        assert_eq!(seq[7], DEFAULT_MAX_BACKOFF);
        assert_eq!(seq[9], DEFAULT_MAX_BACKOFF);
    }

    #[test]
    fn backoff_applies_plus_minus_30_percent_jitter_and_resets_on_network_change() {
        // Arrange
        let mut backoff = ExponentialBackoff::new(BackoffConfig::default());

        // Act: deterministic boundary samples at attempt 0 (500ms base)
        let min_d0 = backoff.next_delay_with_sample(0.0);
        backoff.reset();
        let center_d0 = backoff.next_delay_with_sample(0.5);
        backoff.reset();
        let max_d0 = backoff.next_delay_with_sample(1.0);

        // Advance several failures then trigger OS network recovery
        for _ in 0..8 {
            let _ = backoff.next_delay();
        }
        assert!(backoff.attempt() >= 8);
        backoff.on_network_changed(false);
        assert!(backoff.attempt() >= 8);
        backoff.on_network_changed(true);
        let after_reset = backoff.next_delay_with_sample(0.5);

        // Assert
        assert_eq!(min_d0, Duration::from_millis(350));
        assert_eq!(center_d0, Duration::from_millis(500));
        assert_eq!(max_d0, Duration::from_millis(650));
        assert_eq!(after_reset, Duration::from_millis(500));
        assert_eq!(backoff.attempt(), 1);
    }

    #[test]
    fn backoff_random_samples_stay_within_plus_minus_30_percent_bounds() {
        // Arrange & Act & Assert
        for attempt in 0..8_u32 {
            let probe = ExponentialBackoff::default();
            let base_ms = probe.base_delay_for_attempt(attempt).as_millis();
            let min_allowed = (base_ms * 70) / 100;
            let max_allowed = (base_ms * 130) / 100 + 1;

            for _ in 0..100 {
                let mut b = ExponentialBackoff::default();
                for _ in 0..attempt {
                    let _ = b.next_delay_with_sample(0.5);
                }
                let delay = b.next_delay().as_millis();
                assert!(
                    delay >= min_allowed && delay <= max_allowed,
                    "attempt {attempt}: delay {delay}ms outside [{min_allowed}, {max_allowed}]"
                );
            }
        }
    }

    #[test]
    fn drain_reconnect_delay_respects_server_min_and_max_bounds() {
        // Arrange & Act
        let lo = compute_drain_reconnect_delay_with_sample(1_000, 15_000, 0.0);
        let hi = compute_drain_reconnect_delay_with_sample(1_000, 15_000, 1.0);
        let random_val = compute_drain_reconnect_delay_ms(1_000, 15_000);

        // Assert
        assert_eq!(lo, 1_000);
        assert_eq!(hi, 15_000);
        assert!((1_000..=15_000).contains(&random_val));
    }
}

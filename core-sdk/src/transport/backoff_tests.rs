//! Unit tests for `ExponentialBackoff` jitter and `ServerDraining` reconnect delay calculation.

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

//! Injectable `Clock` trait for deterministic TTL, backoff and JWT testing.

use std::sync::atomic::{AtomicI64, Ordering};

use chrono::{DateTime, TimeZone, Utc};

/// Abstract wall clock so unit tests never rely on real-time sleeps.
pub trait Clock: Send + Sync + std::fmt::Debug {
    /// Current UTC timestamp.
    fn now_utc(&self) -> DateTime<Utc>;

    /// Current Unix timestamp in seconds.
    fn now_unix_secs(&self) -> i64 {
        self.now_utc().timestamp()
    }

    /// Current Unix timestamp in milliseconds.
    fn now_unix_millis(&self) -> i64 {
        self.now_utc().timestamp_millis()
    }
}

/// Production system clock backed by `Utc::now()`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_utc(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// Deterministic clock for unit and integration tests.
#[derive(Debug)]
pub struct FixedClock {
    millis: AtomicI64,
}

impl FixedClock {
    /// Creates a fixed clock starting at the provided UTC timestamp.
    #[must_use]
    pub fn new(at: DateTime<Utc>) -> Self {
        Self {
            millis: AtomicI64::new(at.timestamp_millis()),
        }
    }

    /// Advances the clock forward by `delta_secs` seconds.
    pub fn advance_secs(&self, delta_secs: i64) {
        self.millis
            .fetch_add(delta_secs.saturating_mul(1_000), Ordering::SeqCst);
    }

    /// Sets the clock to an exact UTC timestamp.
    pub fn set(&self, at: DateTime<Utc>) {
        self.millis.store(at.timestamp_millis(), Ordering::SeqCst);
    }
}

impl Clock for FixedClock {
    fn now_utc(&self) -> DateTime<Utc> {
        let ms = self.millis.load(Ordering::SeqCst);
        Utc.timestamp_millis_opt(ms)
            .single()
            .unwrap_or(DateTime::UNIX_EPOCH)
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::{Clock, FixedClock, SystemClock};

    #[test]
    fn fixed_clock_advances_deterministically() {
        // Arrange
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap();
        let clock = FixedClock::new(start);

        // Act
        clock.advance_secs(900);

        // Assert
        assert_eq!(clock.now_unix_secs(), start.timestamp() + 900);
        assert_eq!(clock.now_unix_millis(), (start.timestamp() + 900) * 1_000);
    }

    #[test]
    fn system_clock_returns_positive_timestamp() {
        // Arrange
        let clock = SystemClock;

        // Act
        let ts = clock.now_unix_secs();

        // Assert
        assert!(ts > 1_700_000_000);
    }
}

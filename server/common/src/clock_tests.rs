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

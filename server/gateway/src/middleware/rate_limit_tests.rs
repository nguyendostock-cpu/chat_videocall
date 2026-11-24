use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use governor::clock::FakeRelativeClock;
use uuid::Uuid;

use chat_common::error::{AppError, ErrorCode};

use super::{RateLimitBucket, RateLimitState};

#[test]
fn gcra_auth_strict_allows_5_per_minute_then_returns_rate_limited_with_retry_after() {
    // Arrange
    let clock = FakeRelativeClock::default();
    let limiter = RateLimitState::with_clock(clock.clone(), 1_000);
    let client_ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 15));

    // Act: 5 requests fit in burst
    for _ in 0..5 {
        assert!(
            limiter
                .check_ip(RateLimitBucket::AuthStrictIp, client_ip)
                .is_ok()
        );
    }
    let sixth = limiter.check_ip(RateLimitBucket::AuthStrictIp, client_ip);

    // Advance clock by 12s -> replenishes 1 slot (60s / 5 = 12s per cell)
    clock.advance(Duration::from_secs(12));
    let after_replenish = limiter.check_ip(RateLimitBucket::AuthStrictIp, client_ip);

    // Assert
    assert!(matches!(
        sixth,
        Err(AppError::RateLimited { retry_after_secs }) if retry_after_secs >= 1
    ));
    assert_eq!(sixth.unwrap_err().error_code(), ErrorCode::RateLimited);
    assert!(after_replenish.is_ok());
}

#[test]
fn gcra_cleanup_idle_keys_reclaims_memory_and_respects_max_tracked_keys() {
    // Arrange
    let clock = FakeRelativeClock::default();
    let limiter = RateLimitState::with_clock(clock.clone(), 3);

    for i in 1_u8..=3 {
        let ip = IpAddr::V4(Ipv4Addr::new(192, 0, 2, i));
        limiter.check_ip(RateLimitBucket::AuthStrictIp, ip).unwrap();
    }
    assert_eq!(limiter.total_tracked_keys(), 3);

    // Act: 4th distinct IP before expiry hits bounded key cap
    let saturated = limiter.check_ip(
        RateLimitBucket::AuthStrictIp,
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, 4)),
    );
    assert!(matches!(saturated, Err(AppError::RateLimited { .. })));

    // Advance past full replenishment window -> cleanup reclaims all idle entries
    clock.advance(Duration::from_secs(120));
    let evicted = limiter.cleanup_idle_keys();
    let after_evict = limiter.check_ip(
        RateLimitBucket::AuthStrictIp,
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, 4)),
    );

    // Assert
    assert_eq!(evicted, 3);
    assert!(after_evict.is_ok());
    assert_eq!(limiter.total_tracked_keys(), 1);
}

#[test]
fn gcra_user_bucket_isolates_distinct_users() {
    // Arrange
    let clock = FakeRelativeClock::default();
    let limiter = RateLimitState::with_clock(clock, 100);
    let user_a = Uuid::now_v7();
    let user_b = Uuid::now_v7();

    // Act
    for _ in 0..5 {
        limiter
            .check_user(RateLimitBucket::PasswordChangeUser, user_a)
            .unwrap();
    }
    let user_a_6th = limiter.check_user(RateLimitBucket::PasswordChangeUser, user_a);
    let user_b_1st = limiter.check_user(RateLimitBucket::PasswordChangeUser, user_b);

    // Assert
    assert!(user_a_6th.is_err());
    assert!(user_b_1st.is_ok());
}

#[test]
fn gcra_ws_send_message_bucket_enforces_30_per_10s_with_burst_15() {
    // Arrange
    let clock = FakeRelativeClock::default();
    let limiter = RateLimitState::with_clock(clock.clone(), 100);
    let user_id = Uuid::now_v7();

    // Act: burst of 15 messages passes immediately, 16th is rejected
    for _ in 0..15 {
        assert!(
            limiter
                .check_user(RateLimitBucket::WsSendMessageUser, user_id)
                .is_ok()
        );
    }
    let burst_overflow = limiter.check_user(RateLimitBucket::WsSendMessageUser, user_id);

    // Advance 334ms (~1/30th of 10s) -> replenishes 1 message slot
    clock.advance(Duration::from_millis(334));
    let after_one_slot = limiter.check_user(RateLimitBucket::WsSendMessageUser, user_id);

    // Assert
    assert_eq!(
        RateLimitBucket::WsSendMessageUser.as_str(),
        "ws_send_message_user"
    );
    assert!(matches!(burst_overflow, Err(AppError::RateLimited { .. })));
    assert!(after_one_slot.is_ok());
}

#[test]
fn gcra_abuse_report_bucket_enforces_10_per_hour_per_user_and_reclaims_idle() {
    // Arrange
    let clock = FakeRelativeClock::default();
    let limiter = RateLimitState::with_clock(clock.clone(), 100);
    let user_a = Uuid::now_v7();
    let user_b = Uuid::now_v7();

    // Act: 10 abuse reports fit in 1-hour burst, 11th is rate-limited
    for _ in 0..10 {
        assert!(
            limiter
                .check_user(RateLimitBucket::AbuseReportUser, user_a)
                .is_ok()
        );
    }
    let eleventh = limiter.check_user(RateLimitBucket::AbuseReportUser, user_a);
    let other_user_first = limiter.check_user(RateLimitBucket::AbuseReportUser, user_b);
    let tracked_before_cleanup = limiter.total_tracked_keys();

    // Advance 360s (3600s / 10 = 6m per cell) -> 1 slot replenishes for user_a
    clock.advance(Duration::from_secs(360));
    let after_replenish = limiter.check_user(RateLimitBucket::AbuseReportUser, user_a);

    // Advance past full 1-hour replenishment window -> cleanup reclaims both keys
    clock.advance(Duration::from_secs(7_200));
    let evicted = limiter.cleanup_idle_keys();

    // Assert
    assert_eq!(
        RateLimitBucket::AbuseReportUser.as_str(),
        "abuse_report_user"
    );
    assert!(matches!(
        eleventh,
        Err(AppError::RateLimited { retry_after_secs }) if retry_after_secs >= 1
    ));
    assert_eq!(eleventh.unwrap_err().error_code(), ErrorCode::RateLimited);
    assert!(other_user_first.is_ok());
    assert_eq!(tracked_before_cleanup, 2);
    assert!(after_replenish.is_ok());
    assert_eq!(evicted, 2);
    assert_eq!(limiter.total_tracked_keys(), 0);
}

#[test]
fn gcra_ice_servers_bucket_enforces_10_per_min_per_user_and_reclaims_idle() {
    // Arrange
    let clock = FakeRelativeClock::default();
    let limiter = RateLimitState::with_clock(clock.clone(), 100);
    let user_id = Uuid::now_v7();

    // Act: 10 requests succeed, 11th fails; 6s replenishes 1 slot (60s / 10 = 6s)
    for _ in 0..10 {
        assert!(
            limiter
                .check_user(RateLimitBucket::IceServersUser, user_id)
                .is_ok()
        );
    }
    let eleventh = limiter.check_user(RateLimitBucket::IceServersUser, user_id);
    assert_eq!(limiter.total_tracked_keys(), 1);

    clock.advance(Duration::from_secs(6));
    let after_replenish = limiter.check_user(RateLimitBucket::IceServersUser, user_id);

    clock.advance(Duration::from_secs(120));
    let evicted = limiter.cleanup_idle_keys();

    // Assert
    assert_eq!(RateLimitBucket::IceServersUser.as_str(), "ice_servers_user");
    assert!(matches!(
        eleventh,
        Err(AppError::RateLimited { retry_after_secs }) if retry_after_secs >= 1
    ));
    assert_eq!(eleventh.unwrap_err().error_code(), ErrorCode::RateLimited);
    assert!(after_replenish.is_ok());
    assert_eq!(evicted, 1);
    assert_eq!(limiter.total_tracked_keys(), 0);
}

#[test]
fn gcra_call_initiate_bucket_enforces_5_per_min_per_user_and_reclaims_idle() {
    // Arrange
    let clock = FakeRelativeClock::default();
    let limiter = RateLimitState::with_clock(clock.clone(), 100);
    let caller_a = Uuid::now_v7();
    let caller_b = Uuid::now_v7();

    // Act: 5 call initiations succeed, 6th fails; 12s replenishes 1 slot (60s / 5 = 12s)
    for _ in 0..5 {
        assert!(
            limiter
                .check_user(RateLimitBucket::CallInitiateUser, caller_a)
                .is_ok()
        );
    }
    let sixth = limiter.check_user(RateLimitBucket::CallInitiateUser, caller_a);
    let caller_b_first = limiter.check_user(RateLimitBucket::CallInitiateUser, caller_b);
    let tracked_before_cleanup = limiter.total_tracked_keys();

    clock.advance(Duration::from_secs(12));
    let after_replenish = limiter.check_user(RateLimitBucket::CallInitiateUser, caller_a);

    clock.advance(Duration::from_secs(120));
    let evicted = limiter.cleanup_idle_keys();

    // Assert
    assert_eq!(
        RateLimitBucket::CallInitiateUser.as_str(),
        "call_initiate_user"
    );
    assert!(matches!(
        sixth,
        Err(AppError::RateLimited { retry_after_secs }) if retry_after_secs >= 1
    ));
    assert_eq!(sixth.unwrap_err().error_code(), ErrorCode::RateLimited);
    assert!(caller_b_first.is_ok());
    assert_eq!(tracked_before_cleanup, 2);
    assert!(after_replenish.is_ok());
    assert_eq!(evicted, 2);
    assert_eq!(limiter.total_tracked_keys(), 0);
}

#[test]
fn gcra_sfu_token_bucket_enforces_20_per_min_per_user_and_reclaims_idle() {
    // Arrange
    let clock = FakeRelativeClock::default();
    let limiter = RateLimitState::with_clock(clock.clone(), 100);
    let user_a = Uuid::now_v7();
    let user_b = Uuid::now_v7();

    // Act: 20 token requests pass, 21st returns RateLimited; 3s replenishes 1 slot (60s / 20 = 3s)
    for _ in 0..20 {
        assert!(
            limiter
                .check_user(RateLimitBucket::SfuTokenUser, user_a)
                .is_ok()
        );
    }
    let twenty_first = limiter.check_user(RateLimitBucket::SfuTokenUser, user_a);
    let user_b_first = limiter.check_user(RateLimitBucket::SfuTokenUser, user_b);
    let tracked_before_cleanup = limiter.total_tracked_keys();

    clock.advance(Duration::from_secs(3));
    let after_replenish = limiter.check_user(RateLimitBucket::SfuTokenUser, user_a);

    clock.advance(Duration::from_secs(120));
    let evicted = limiter.cleanup_idle_keys();

    // Assert
    assert_eq!(RateLimitBucket::SfuTokenUser.as_str(), "sfu_token_user");
    assert!(matches!(
        twenty_first,
        Err(AppError::RateLimited { retry_after_secs }) if retry_after_secs >= 1
    ));
    assert_eq!(
        twenty_first.unwrap_err().error_code(),
        ErrorCode::RateLimited
    );
    assert!(user_b_first.is_ok());
    assert_eq!(tracked_before_cleanup, 2);
    assert!(after_replenish.is_ok());
    assert_eq!(evicted, 2);
    assert_eq!(limiter.total_tracked_keys(), 0);
}

#[test]
fn gcra_phase4_e2ee_and_telemetry_buckets_enforce_quotas() {
    let clock = FakeRelativeClock::default();
    let limiter = RateLimitState::with_clock(clock.clone(), 100);
    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();

    for _ in 0..20 {
        limiter
            .check_user(RateLimitBucket::E2eeKeysUser, user_id)
            .unwrap();
    }
    assert!(
        limiter
            .check_user(RateLimitBucket::E2eeKeysUser, user_id)
            .is_err()
    );
    for _ in 0..60 {
        limiter
            .check_user(RateLimitBucket::E2eeBundleFetchUser, user_id)
            .unwrap();
    }
    assert!(
        limiter
            .check_user(RateLimitBucket::E2eeBundleFetchUser, user_id)
            .is_err()
    );
    for _ in 0..30 {
        limiter
            .check_user(RateLimitBucket::E2eeSenderKeysUser, user_id)
            .unwrap();
    }
    assert!(
        limiter
            .check_user(RateLimitBucket::E2eeSenderKeysUser, user_id)
            .is_err()
    );
    for _ in 0..12 {
        limiter
            .check_device(RateLimitBucket::TelemetryDevice, device_id)
            .unwrap();
    }
    assert!(
        limiter
            .check_device(RateLimitBucket::TelemetryDevice, device_id)
            .is_err()
    );
    assert_eq!(RateLimitBucket::E2eeKeysUser.as_str(), "e2ee_keys_user");
    assert_eq!(
        RateLimitBucket::E2eeBundleFetchUser.as_str(),
        "e2ee_bundle_fetch_user"
    );
    assert_eq!(
        RateLimitBucket::E2eeSenderKeysUser.as_str(),
        "e2ee_sender_keys_user"
    );
    assert_eq!(
        RateLimitBucket::TelemetryDevice.as_str(),
        "telemetry_device"
    );

    clock.advance(Duration::from_secs(120));
    assert_eq!(limiter.cleanup_idle_keys(), 4);
}

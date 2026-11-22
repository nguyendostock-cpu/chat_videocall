use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeZone, Utc};

use chat_common::clock::FixedClock;
use chat_common::error::{AppError, ErrorCode};

use super::{
    CircuitBreaker, CircuitBreakerConfig, CircuitState, ExternalCircuitBreakers, ExternalService,
    MAX_EXTERNAL_CONNECT_TIMEOUT, MAX_EXTERNAL_READ_TIMEOUT,
};

fn test_clock() -> Arc<FixedClock> {
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    Arc::new(FixedClock::new(start))
}

#[test]
fn config_rejects_timeouts_above_5s_connect_or_10s_read() {
    // Arrange
    let bad_connect = CircuitBreakerConfig {
        connect_timeout: MAX_EXTERNAL_CONNECT_TIMEOUT + Duration::from_millis(1),
        ..CircuitBreakerConfig::default_for(ExternalService::ObjectStorage)
    };
    let bad_read = CircuitBreakerConfig {
        read_timeout: MAX_EXTERNAL_READ_TIMEOUT + Duration::from_millis(1),
        ..CircuitBreakerConfig::default_for(ExternalService::PushApns)
    };
    let ok_cfg = CircuitBreakerConfig::default_for(ExternalService::Smtp);

    // Act & Assert
    assert!(bad_connect.validate().is_err());
    assert!(bad_read.validate().is_err());
    assert!(ok_cfg.validate().is_ok());
}

#[test]
fn circuit_breaker_transitions_closed_open_half_open_and_recovers_to_closed() {
    // Arrange
    let clock = test_clock();
    let cfg = CircuitBreakerConfig {
        service: ExternalService::PushFcm,
        failure_threshold: 3,
        half_open_success_threshold: 2,
        half_open_max_probes: 1,
        open_cooldown: Duration::from_secs(30),
        connect_timeout: Duration::from_secs(3),
        read_timeout: Duration::from_secs(8),
    };
    let breaker = CircuitBreaker::with_clock(
        cfg,
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    )
    .expect("valid breaker");

    // Act 1: 3 consecutive failures trip Closed -> Open
    assert_eq!(breaker.state(), CircuitState::Closed);
    for _ in 0..3 {
        breaker.acquire_permit().unwrap().record_failure();
    }
    assert_eq!(breaker.state(), CircuitState::Open);

    // Act 2: while Open before cooldown, acquire_permit fails fast
    let fast_fail = breaker
        .acquire_permit()
        .expect_err("must reject while Open");
    assert_eq!(fast_fail.error_code(), ErrorCode::ServiceUnavailable);

    // Act 3: advance past 30s cooldown -> HalfOpen allows 1 probe, blocks 2nd concurrent probe
    clock.advance_secs(30);
    assert_eq!(breaker.state(), CircuitState::HalfOpen);
    let probe1 = breaker.acquire_permit().expect("first probe allowed");
    assert!(
        breaker.acquire_permit().is_err(),
        "2nd concurrent probe rejected"
    );

    // Probe 1 succeeds -> still HalfOpen (needs 2 successes)
    probe1.record_success();
    assert_eq!(breaker.state(), CircuitState::HalfOpen);

    // Probe 2 succeeds -> transitions back to Closed
    let probe2 = breaker.acquire_permit().expect("second probe allowed");
    probe2.record_success();
    assert_eq!(breaker.state(), CircuitState::Closed);
}

#[test]
fn half_open_probe_failure_immediately_reopens_circuit() {
    // Arrange
    let clock = test_clock();
    let cfg = CircuitBreakerConfig {
        service: ExternalService::Smtp,
        failure_threshold: 2,
        half_open_success_threshold: 2,
        half_open_max_probes: 1,
        open_cooldown: Duration::from_secs(15),
        connect_timeout: Duration::from_secs(5),
        read_timeout: Duration::from_secs(10),
    };
    let breaker = CircuitBreaker::with_clock(
        cfg,
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    )
    .unwrap();

    breaker.acquire_permit().unwrap().record_failure();
    breaker.acquire_permit().unwrap().record_failure();
    assert_eq!(breaker.state(), CircuitState::Open);

    // Act: cooldown elapses -> HalfOpen -> probe fails -> back to Open
    clock.advance_secs(15);
    let probe = breaker.acquire_permit().expect("probe allowed");
    probe.record_failure();

    // Assert
    assert_eq!(breaker.state(), CircuitState::Open);
    assert!(breaker.acquire_permit().is_err());
}

#[tokio::test]
async fn call_enforces_explicit_read_timeout_and_trips_breaker() {
    // Arrange
    let clock = test_clock();
    let cfg = CircuitBreakerConfig {
        service: ExternalService::ObjectStorage,
        failure_threshold: 1,
        half_open_success_threshold: 1,
        half_open_max_probes: 1,
        open_cooldown: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(5),
        read_timeout: Duration::from_millis(60),
    };
    let breaker = CircuitBreaker::with_clock(cfg, clock).unwrap();

    // Act: operation hangs longer than the configured read_timeout
    let res: Result<(), AppError> = breaker
        .call(|| async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            Ok(())
        })
        .await;

    // Assert
    assert!(matches!(
        res,
        Err(AppError::ExternalUnavailable { service: "s3_r2" })
    ));
    assert_eq!(breaker.state(), CircuitState::Open);
}

#[test]
fn external_circuit_breakers_bundle_builds_all_four_services_and_http_client() {
    // Arrange & Act
    let bundle = ExternalCircuitBreakers::with_defaults(test_clock()).unwrap();
    let client = bundle.object_storage.config().build_http_client();

    // Assert
    assert_eq!(bundle.object_storage.config().service.as_str(), "s3_r2");
    assert_eq!(bundle.smtp.config().service.as_str(), "smtp");
    assert_eq!(bundle.push_apns.config().service.as_str(), "push_apns");
    assert_eq!(bundle.push_fcm.config().service.as_str(), "push_fcm");
    assert!(client.is_ok());
}

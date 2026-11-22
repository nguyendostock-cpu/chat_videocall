//! Circuit breaker (`Closed` / `Open` / `HalfOpen`) and explicit timeouts for external services
//! (`S3/R2`, `SMTP`, `APNs`, `FCM`) (`WP-03`, `US-039`, `system-architecture.md` §5).
//!
//! Enforces strict fault-isolation budgets:
//! - Connect timeout `<= 5s`
//! - Read / total call timeout `<= 10s`
//! - Fast-fail `AppError::ExternalUnavailable` while `Open` so external outages never exhaust
//!   Tokio tasks, HTTP pools, or RAM on a 2 GB VPS.

use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use metrics::{counter, gauge};
use tracing::{info, warn};

use chat_common::clock::{Clock, SystemClock};
use chat_common::error::AppError;

/// Hard maximum allowed connect timeout for external calls (5 seconds, `US-039`).
pub const MAX_EXTERNAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Hard maximum allowed read / total timeout for external calls (10 seconds, `US-039`).
pub const MAX_EXTERNAL_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Default cooldown before an `Open` circuit allows `HalfOpen` probe requests (30 seconds).
pub const DEFAULT_OPEN_COOLDOWN: Duration = Duration::from_secs(30);
/// Default consecutive failures required to trip the circuit from `Closed` to `Open`.
pub const DEFAULT_FAILURE_THRESHOLD: u32 = 5;
/// Default consecutive successes in `HalfOpen` required to recover to `Closed`.
pub const DEFAULT_HALF_OPEN_SUCCESS_THRESHOLD: u32 = 2;
/// Default max concurrent probe requests while in `HalfOpen`.
pub const DEFAULT_HALF_OPEN_MAX_PROBES: u32 = 1;

/// External downstream dependencies protected by dedicated circuit breakers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExternalService {
    /// Object Storage S3 / Cloudflare R2 (`HEAD`, `Range 8 KiB`, `DeleteObject`).
    ObjectStorage,
    /// Transactional SMTP relay (password reset & verification emails).
    Smtp,
    /// Apple APNs / `PushKit` `VoIP` HTTP/2 push gateway.
    PushApns,
    /// Google FCM HTTP/2 data push gateway.
    PushFcm,
}

impl ExternalService {
    /// Low-cardinality service identifier safe for metrics, logs, and `AppError::ExternalUnavailable`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ObjectStorage => "s3_r2",
            Self::Smtp => "smtp",
            Self::PushApns => "push_apns",
            Self::PushFcm => "push_fcm",
        }
    }
}

/// Public snapshot of a circuit breaker's state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitState {
    /// Normal operation: calls flow through; consecutive failures are counted.
    Closed,
    /// Tripped: calls fail fast with `AppError::ExternalUnavailable` until cooldown expires.
    Open,
    /// Probing recovery: a bounded number of probe calls are allowed through.
    HalfOpen,
}

impl CircuitState {
    const fn metric_value(self) -> f64 {
        match self {
            Self::Closed => 0.0,
            Self::HalfOpen => 1.0,
            Self::Open => 2.0,
        }
    }
}

/// Validated configuration for a [`CircuitBreaker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CircuitBreakerConfig {
    pub service: ExternalService,
    pub failure_threshold: u32,
    pub half_open_success_threshold: u32,
    pub half_open_max_probes: u32,
    pub open_cooldown: Duration,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
}

impl CircuitBreakerConfig {
    /// Returns a production-safe default configuration for `service` (`connect <= 5s`, `read <= 10s`).
    #[must_use]
    pub const fn default_for(service: ExternalService) -> Self {
        Self {
            service,
            failure_threshold: DEFAULT_FAILURE_THRESHOLD,
            half_open_success_threshold: DEFAULT_HALF_OPEN_SUCCESS_THRESHOLD,
            half_open_max_probes: DEFAULT_HALF_OPEN_MAX_PROBES,
            open_cooldown: DEFAULT_OPEN_COOLDOWN,
            connect_timeout: MAX_EXTERNAL_CONNECT_TIMEOUT,
            read_timeout: MAX_EXTERNAL_READ_TIMEOUT,
        }
    }

    /// Validates timeout ceilings (`connect <= 5s`, `read <= 10s`) and non-zero thresholds.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.failure_threshold == 0 {
            return Err(AppError::InvalidInput {
                message: "circuit breaker failure_threshold must be >= 1".to_owned(),
            });
        }
        if self.half_open_success_threshold == 0 {
            return Err(AppError::InvalidInput {
                message: "circuit breaker half_open_success_threshold must be >= 1".to_owned(),
            });
        }
        if self.half_open_max_probes == 0 {
            return Err(AppError::InvalidInput {
                message: "circuit breaker half_open_max_probes must be >= 1".to_owned(),
            });
        }
        if self.open_cooldown.is_zero() {
            return Err(AppError::InvalidInput {
                message: "circuit breaker open_cooldown must be > 0".to_owned(),
            });
        }
        if self.connect_timeout.is_zero() || self.connect_timeout > MAX_EXTERNAL_CONNECT_TIMEOUT {
            return Err(AppError::InvalidInput {
                message: "circuit breaker connect_timeout must be within 1ms..=5s".to_owned(),
            });
        }
        if self.read_timeout.is_zero() || self.read_timeout > MAX_EXTERNAL_READ_TIMEOUT {
            return Err(AppError::InvalidInput {
                message: "circuit breaker read_timeout must be within 1ms..=10s".to_owned(),
            });
        }
        Ok(())
    }

    /// Builds a `reqwest::Client` pre-configured with explicit `connect_timeout` (`<= 5s`)
    /// and `read_timeout` (`<= 10s`) for HTTP/2 external calls (S3/R2, APNs, FCM).
    pub fn build_http_client(&self) -> Result<reqwest::Client, AppError> {
        self.validate()?;
        reqwest::Client::builder()
            .connect_timeout(self.connect_timeout)
            .timeout(self.read_timeout)
            .pool_max_idle_per_host(4)
            .build()
            .map_err(|err| AppError::Internal(Box::new(err)))
    }
}

#[derive(Debug, Clone, Copy)]
enum InnerState {
    Closed {
        consecutive_failures: u32,
    },
    Open {
        opened_at_ms: i64,
    },
    HalfOpen {
        in_flight_probes: u32,
        consecutive_successes: u32,
    },
}

/// Thread-safe, lock-free-across-await circuit breaker with injectable [`Clock`].
pub struct CircuitBreaker {
    config: CircuitBreakerConfig,
    state: Arc<Mutex<InnerState>>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for CircuitBreaker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CircuitBreaker")
            .field("service", &self.config.service)
            .field("state", &self.state())
            .field("connect_timeout", &self.config.connect_timeout)
            .field("read_timeout", &self.config.read_timeout)
            .finish_non_exhaustive()
    }
}

/// RAII lease returned when a call is admitted through [`CircuitBreaker::acquire_permit`].
///
/// If dropped without calling [`Self::record_success`] or [`Self::record_failure`] (for example,
/// when the caller's future is cancelled mid-flight), it releases any `HalfOpen` probe slot so
/// the breaker can never wedge permanently.
#[derive(Debug)]
pub struct CircuitPermit {
    service: ExternalService,
    state: Arc<Mutex<InnerState>>,
    clock: Arc<dyn Clock>,
    config: CircuitBreakerConfig,
    settled: bool,
}

impl CircuitPermit {
    /// Marks the protected operation as succeeded and updates the breaker state machine.
    pub fn record_success(mut self) {
        self.settled = true;
        record_outcome_success(&self.state, &self.config);
    }

    /// Marks the protected operation as failed (error or timeout) and updates the breaker state.
    pub fn record_failure(mut self) {
        self.settled = true;
        record_outcome_failure(&self.state, &self.config, self.clock.now_unix_millis());
    }
}

impl Drop for CircuitPermit {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        // Task cancelled before completion: release HalfOpen probe slot without wedging.
        let mut guard = lock_state(&self.state, self.service);
        if let InnerState::HalfOpen {
            in_flight_probes, ..
        } = &mut *guard
        {
            *in_flight_probes = in_flight_probes.saturating_sub(1);
        }
    }
}

impl CircuitBreaker {
    /// Creates a new validated [`CircuitBreaker`] using [`SystemClock`].
    pub fn new(config: CircuitBreakerConfig) -> Result<Self, AppError> {
        Self::with_clock(config, Arc::new(SystemClock))
    }

    /// Creates a new validated [`CircuitBreaker`] with an injectable [`Clock`] for tests.
    pub fn with_clock(
        config: CircuitBreakerConfig,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, AppError> {
        config.validate()?;
        record_state_gauge(config.service, CircuitState::Closed);
        Ok(Self {
            config,
            state: Arc::new(Mutex::new(InnerState::Closed {
                consecutive_failures: 0,
            })),
            clock,
        })
    }

    /// Returns the immutable configuration of this breaker.
    #[must_use]
    pub const fn config(&self) -> &CircuitBreakerConfig {
        &self.config
    }

    /// Returns the effective current [`CircuitState`] (evaluating `Open` -> `HalfOpen` cooldown).
    #[must_use]
    pub fn state(&self) -> CircuitState {
        let now_ms = self.clock.now_unix_millis();
        let guard = lock_state(&self.state, self.config.service);
        match *guard {
            InnerState::Closed { .. } => CircuitState::Closed,
            InnerState::Open { opened_at_ms } => {
                if self.cooldown_elapsed(opened_at_ms, now_ms) {
                    CircuitState::HalfOpen
                } else {
                    CircuitState::Open
                }
            }
            InnerState::HalfOpen { .. } => CircuitState::HalfOpen,
        }
    }

    /// Attempts to admit an external call. Fails fast with `AppError::ExternalUnavailable`
    /// when `Open` (before cooldown) or when `HalfOpen` probe slots are saturated.
    pub fn acquire_permit(&self) -> Result<CircuitPermit, AppError> {
        let now_ms = self.clock.now_unix_millis();
        let mut guard = lock_state(&self.state, self.config.service);

        match *guard {
            InnerState::Closed { .. } => {}
            InnerState::Open { opened_at_ms } => {
                if self.cooldown_elapsed(opened_at_ms, now_ms) {
                    *guard = InnerState::HalfOpen {
                        in_flight_probes: 1,
                        consecutive_successes: 0,
                    };
                    record_state_gauge(self.config.service, CircuitState::HalfOpen);
                    info!(
                        service = "gateway",
                        external_service = self.config.service.as_str(),
                        "circuit breaker transitioned Open -> HalfOpen"
                    );
                } else {
                    counter!(
                        "circuit_breaker_rejected_total",
                        "service" => self.config.service.as_str()
                    )
                    .increment(1);
                    return Err(AppError::ExternalUnavailable {
                        service: self.config.service.as_str(),
                    });
                }
            }
            InnerState::HalfOpen {
                in_flight_probes,
                consecutive_successes,
            } => {
                if in_flight_probes >= self.config.half_open_max_probes {
                    counter!(
                        "circuit_breaker_rejected_total",
                        "service" => self.config.service.as_str()
                    )
                    .increment(1);
                    return Err(AppError::ExternalUnavailable {
                        service: self.config.service.as_str(),
                    });
                }
                *guard = InnerState::HalfOpen {
                    in_flight_probes: in_flight_probes.saturating_add(1),
                    consecutive_successes,
                };
            }
        }
        drop(guard);

        Ok(CircuitPermit {
            service: self.config.service,
            state: Arc::clone(&self.state),
            clock: Arc::clone(&self.clock),
            config: self.config.clone(),
            settled: false,
        })
    }

    /// Executes an asynchronous external call guarded by this circuit breaker AND enforces
    /// the configured explicit `read_timeout` (`<= 10s`).
    ///
    /// Both `Err(_)` and timeouts count as failures; `Ok(val)` counts as a success.
    pub async fn call<F, Fut, T>(&self, op: F) -> Result<T, AppError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, AppError>>,
    {
        let permit = self.acquire_permit()?;
        match tokio::time::timeout(self.config.read_timeout, op()).await {
            Ok(Ok(value)) => {
                permit.record_success();
                Ok(value)
            }
            Ok(Err(err)) => {
                permit.record_failure();
                Err(err)
            }
            Err(_elapsed) => {
                permit.record_failure();
                warn!(
                    service = "gateway",
                    external_service = self.config.service.as_str(),
                    timeout_ms =
                        u64::try_from(self.config.read_timeout.as_millis()).unwrap_or(10_000),
                    "external dependency call timed out"
                );
                Err(AppError::ExternalUnavailable {
                    service: self.config.service.as_str(),
                })
            }
        }
    }

    fn cooldown_elapsed(&self, opened_at_ms: i64, now_ms: i64) -> bool {
        let cooldown_ms = i64::try_from(self.config.open_cooldown.as_millis()).unwrap_or(i64::MAX);
        now_ms.saturating_sub(opened_at_ms) >= cooldown_ms
    }
}

/// Pre-configured bundle of circuit breakers for all external dependencies (`S3/R2`, `SMTP`,
/// `APNs`, `FCM`), ready for `WP-09` to store in `AppState`.
#[derive(Debug, Clone)]
pub struct ExternalCircuitBreakers {
    pub object_storage: Arc<CircuitBreaker>,
    pub smtp: Arc<CircuitBreaker>,
    pub push_apns: Arc<CircuitBreaker>,
    pub push_fcm: Arc<CircuitBreaker>,
}

impl ExternalCircuitBreakers {
    /// Builds all four external breakers with validated default timeouts (`connect <= 5s`, `read <= 10s`).
    pub fn with_defaults(clock: Arc<dyn Clock>) -> Result<Self, AppError> {
        Ok(Self {
            object_storage: Arc::new(CircuitBreaker::with_clock(
                CircuitBreakerConfig::default_for(ExternalService::ObjectStorage),
                Arc::clone(&clock),
            )?),
            smtp: Arc::new(CircuitBreaker::with_clock(
                CircuitBreakerConfig::default_for(ExternalService::Smtp),
                Arc::clone(&clock),
            )?),
            push_apns: Arc::new(CircuitBreaker::with_clock(
                CircuitBreakerConfig::default_for(ExternalService::PushApns),
                Arc::clone(&clock),
            )?),
            push_fcm: Arc::new(CircuitBreaker::with_clock(
                CircuitBreakerConfig::default_for(ExternalService::PushFcm),
                clock,
            )?),
        })
    }
}

fn record_outcome_success(state: &Mutex<InnerState>, config: &CircuitBreakerConfig) {
    let mut guard = lock_state(state, config.service);
    match *guard {
        InnerState::Closed { .. } => {
            *guard = InnerState::Closed {
                consecutive_failures: 0,
            };
        }
        InnerState::HalfOpen {
            in_flight_probes,
            consecutive_successes,
        } => {
            let next_successes = consecutive_successes.saturating_add(1);
            let next_in_flight = in_flight_probes.saturating_sub(1);
            if next_successes >= config.half_open_success_threshold {
                *guard = InnerState::Closed {
                    consecutive_failures: 0,
                };
                record_state_gauge(config.service, CircuitState::Closed);
                info!(
                    service = "gateway",
                    external_service = config.service.as_str(),
                    "circuit breaker recovered HalfOpen -> Closed"
                );
            } else {
                *guard = InnerState::HalfOpen {
                    in_flight_probes: next_in_flight,
                    consecutive_successes: next_successes,
                };
            }
        }
        InnerState::Open { .. } => {}
    }
}

fn record_outcome_failure(state: &Mutex<InnerState>, config: &CircuitBreakerConfig, now_ms: i64) {
    let mut guard = lock_state(state, config.service);
    match *guard {
        InnerState::Closed {
            consecutive_failures,
        } => {
            let next_failures = consecutive_failures.saturating_add(1);
            if next_failures >= config.failure_threshold {
                *guard = InnerState::Open {
                    opened_at_ms: now_ms,
                };
                record_state_gauge(config.service, CircuitState::Open);
                counter!(
                    "circuit_breaker_trips_total",
                    "service" => config.service.as_str()
                )
                .increment(1);
                warn!(
                    service = "gateway",
                    external_service = config.service.as_str(),
                    consecutive_failures = next_failures,
                    "circuit breaker tripped Closed -> Open"
                );
            } else {
                *guard = InnerState::Closed {
                    consecutive_failures: next_failures,
                };
            }
        }
        InnerState::HalfOpen { .. } => {
            *guard = InnerState::Open {
                opened_at_ms: now_ms,
            };
            record_state_gauge(config.service, CircuitState::Open);
            counter!(
                "circuit_breaker_trips_total",
                "service" => config.service.as_str()
            )
            .increment(1);
            warn!(
                service = "gateway",
                external_service = config.service.as_str(),
                "circuit breaker probe failed; re-opening HalfOpen -> Open"
            );
        }
        InnerState::Open { .. } => {}
    }
}

fn lock_state(state: &Mutex<InnerState>, service: ExternalService) -> MutexGuard<'_, InnerState> {
    match state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            warn!(
                service = "gateway",
                external_service = service.as_str(),
                "circuit_breaker mutex poisoned; recovering"
            );
            poisoned.into_inner()
        }
    }
}

fn record_state_gauge(service: ExternalService, state: CircuitState) {
    gauge!("circuit_breaker_state", "service" => service.as_str()).set(state.metric_value());
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use chrono::{TimeZone, Utc};

    use chat_common::clock::FixedClock;
    use chat_common::error::{AppError, ErrorCode};

    use super::{
        CircuitBreaker, CircuitBreakerConfig, CircuitState, ExternalCircuitBreakers,
        ExternalService, MAX_EXTERNAL_CONNECT_TIMEOUT, MAX_EXTERNAL_READ_TIMEOUT,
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
}

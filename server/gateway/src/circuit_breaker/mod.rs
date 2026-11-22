//! Circuit breaker (`Closed` / `Open` / `HalfOpen`) and explicit timeouts for external services
//! (`S3/R2`, `SMTP`, `APNs`, `FCM`) (`WP-03`, `US-039`, `system-architecture.md` §5).
//!
//! Enforces strict fault-isolation budgets:
//! - Connect timeout `<= 5s`
//! - Read / total call timeout `<= 10s`
//! - Fast-fail `AppError::ExternalUnavailable` while `Open` so external outages never exhaust
//!   Tokio tasks, HTTP pools, or RAM on a 2 GB VPS.

mod domain;

use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};

use metrics::{counter, gauge};
use tracing::{info, warn};

use chat_common::clock::{Clock, SystemClock};
use chat_common::error::AppError;

use domain::{AdmitDecision, InnerState, TripReason};
pub use domain::{
    CircuitBreakerConfig, CircuitState, DEFAULT_FAILURE_THRESHOLD, DEFAULT_HALF_OPEN_MAX_PROBES,
    DEFAULT_HALF_OPEN_SUCCESS_THRESHOLD, DEFAULT_OPEN_COOLDOWN, ExternalService,
    MAX_EXTERNAL_CONNECT_TIMEOUT, MAX_EXTERNAL_READ_TIMEOUT,
};

impl CircuitBreakerConfig {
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
        guard.release_cancelled_probe();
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
            state: Arc::new(Mutex::new(InnerState::initial())),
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
        guard.effective_state(&self.config, now_ms)
    }

    /// Attempts to admit an external call. Fails fast with `AppError::ExternalUnavailable`
    /// when `Open` (before cooldown) or when `HalfOpen` probe slots are saturated.
    pub fn acquire_permit(&self) -> Result<CircuitPermit, AppError> {
        let now_ms = self.clock.now_unix_millis();
        let decision = {
            let mut guard = lock_state(&self.state, self.config.service);
            guard.try_admit(&self.config, now_ms)
        };

        match decision {
            AdmitDecision::Admitted => {}
            AdmitDecision::TransitionedToHalfOpen => {
                record_state_gauge(self.config.service, CircuitState::HalfOpen);
                info!(
                    service = "gateway",
                    external_service = self.config.service.as_str(),
                    "circuit breaker transitioned Open -> HalfOpen"
                );
            }
            AdmitDecision::Rejected => {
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
    let recovered = {
        let mut guard = lock_state(state, config.service);
        guard.record_success(config)
    };
    if recovered {
        record_state_gauge(config.service, CircuitState::Closed);
        info!(
            service = "gateway",
            external_service = config.service.as_str(),
            "circuit breaker recovered HalfOpen -> Closed"
        );
    }
}

fn record_outcome_failure(state: &Mutex<InnerState>, config: &CircuitBreakerConfig, now_ms: i64) {
    let tripped = {
        let mut guard = lock_state(state, config.service);
        guard.record_failure(config, now_ms)
    };
    let Some(reason) = tripped else {
        return;
    };

    record_state_gauge(config.service, CircuitState::Open);
    counter!(
        "circuit_breaker_trips_total",
        "service" => config.service.as_str()
    )
    .increment(1);
    log_circuit_trip(config.service, reason);
}

fn log_circuit_trip(service: ExternalService, reason: TripReason) {
    let (consecutive_failures, msg) = match reason {
        TripReason::ClosedThresholdReached {
            consecutive_failures,
        } => (
            consecutive_failures,
            "circuit breaker tripped Closed -> Open",
        ),
        TripReason::HalfOpenProbeFailed => (
            0,
            "circuit breaker probe failed; re-opening HalfOpen -> Open",
        ),
    };
    warn!(
        service = "gateway",
        external_service = service.as_str(),
        consecutive_failures,
        "{msg}"
    );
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
mod tests;

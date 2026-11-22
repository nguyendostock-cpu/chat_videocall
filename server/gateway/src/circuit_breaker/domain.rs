//! Pure circuit-breaker domain types, config validation, and state machine transitions
//! (`WP-03`, `US-039`, `system-architecture.md` §5).
//!
//! Functional Core: 0% HTTP, 0% Tokio, 0% SQL, 0% wall-clock I/O.

use std::time::Duration;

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
    pub(super) const fn metric_value(self) -> f64 {
        match self {
            Self::Closed => 0.0,
            Self::HalfOpen => 1.0,
            Self::Open => 2.0,
        }
    }
}

/// Validated configuration for a [`super::CircuitBreaker`].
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

    pub(super) fn cooldown_elapsed(&self, opened_at_ms: i64, now_ms: i64) -> bool {
        let cooldown_ms = i64::try_from(self.open_cooldown.as_millis()).unwrap_or(i64::MAX);
        now_ms.saturating_sub(opened_at_ms) >= cooldown_ms
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum InnerState {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AdmitDecision {
    Admitted,
    TransitionedToHalfOpen,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TripReason {
    ClosedThresholdReached { consecutive_failures: u32 },
    HalfOpenProbeFailed,
}

impl InnerState {
    pub(super) const fn initial() -> Self {
        Self::Closed {
            consecutive_failures: 0,
        }
    }

    pub(super) fn effective_state(
        self,
        config: &CircuitBreakerConfig,
        now_ms: i64,
    ) -> CircuitState {
        match self {
            Self::Closed { .. } => CircuitState::Closed,
            Self::Open { opened_at_ms } => {
                if config.cooldown_elapsed(opened_at_ms, now_ms) {
                    CircuitState::HalfOpen
                } else {
                    CircuitState::Open
                }
            }
            Self::HalfOpen { .. } => CircuitState::HalfOpen,
        }
    }

    pub(super) fn try_admit(
        &mut self,
        config: &CircuitBreakerConfig,
        now_ms: i64,
    ) -> AdmitDecision {
        match *self {
            Self::Closed { .. } => AdmitDecision::Admitted,
            Self::Open { opened_at_ms } => {
                if config.cooldown_elapsed(opened_at_ms, now_ms) {
                    *self = Self::HalfOpen {
                        in_flight_probes: 1,
                        consecutive_successes: 0,
                    };
                    AdmitDecision::TransitionedToHalfOpen
                } else {
                    AdmitDecision::Rejected
                }
            }
            Self::HalfOpen {
                in_flight_probes,
                consecutive_successes,
            } => {
                if in_flight_probes >= config.half_open_max_probes {
                    return AdmitDecision::Rejected;
                }
                *self = Self::HalfOpen {
                    in_flight_probes: in_flight_probes.saturating_add(1),
                    consecutive_successes,
                };
                AdmitDecision::Admitted
            }
        }
    }

    /// Applies a call success; returns `true` when transitioning `HalfOpen -> Closed`.
    pub(super) fn record_success(&mut self, config: &CircuitBreakerConfig) -> bool {
        match *self {
            Self::Closed { .. } => {
                *self = Self::Closed {
                    consecutive_failures: 0,
                };
                false
            }
            Self::HalfOpen {
                in_flight_probes,
                consecutive_successes,
            } => {
                let next_successes = consecutive_successes.saturating_add(1);
                let next_in_flight = in_flight_probes.saturating_sub(1);
                if next_successes >= config.half_open_success_threshold {
                    *self = Self::Closed {
                        consecutive_failures: 0,
                    };
                    true
                } else {
                    *self = Self::HalfOpen {
                        in_flight_probes: next_in_flight,
                        consecutive_successes: next_successes,
                    };
                    false
                }
            }
            Self::Open { .. } => false,
        }
    }

    /// Applies a call failure; returns `Some(TripReason)` whenever the breaker enters `Open`.
    pub(super) fn record_failure(
        &mut self,
        config: &CircuitBreakerConfig,
        now_ms: i64,
    ) -> Option<TripReason> {
        match *self {
            Self::Closed {
                consecutive_failures,
            } => {
                let next_failures = consecutive_failures.saturating_add(1);
                if next_failures >= config.failure_threshold {
                    *self = Self::Open {
                        opened_at_ms: now_ms,
                    };
                    Some(TripReason::ClosedThresholdReached {
                        consecutive_failures: next_failures,
                    })
                } else {
                    *self = Self::Closed {
                        consecutive_failures: next_failures,
                    };
                    None
                }
            }
            Self::HalfOpen { .. } => {
                *self = Self::Open {
                    opened_at_ms: now_ms,
                };
                Some(TripReason::HalfOpenProbeFailed)
            }
            Self::Open { .. } => None,
        }
    }

    pub(super) fn release_cancelled_probe(&mut self) {
        if let Self::HalfOpen {
            in_flight_probes, ..
        } = self
        {
            *in_flight_probes = in_flight_probes.saturating_sub(1);
        }
    }
}

//! Pure Functional Core for liveness and readiness evaluation (`US-041`).

use super::types::{HealthzResponse, ReadyzResponse};

/// Pure readiness evaluation result mapping cleanly to HTTP status and body.
#[derive(Debug, Clone)]
pub(crate) struct ReadinessEvaluation {
    pub(crate) is_ready: bool,
    pub(crate) payload: ReadyzResponse,
}

/// Constructs the constant liveness response payload.
#[must_use]
pub(crate) const fn build_healthz_response() -> HealthzResponse {
    HealthzResponse { status: "ok" }
}

/// Evaluates readiness from draining state and database health (pure, deterministic).
#[must_use]
pub(crate) const fn evaluate_readiness(is_draining: bool, db_ok: bool) -> ReadinessEvaluation {
    if is_draining {
        return ReadinessEvaluation {
            is_ready: false,
            payload: ReadyzResponse {
                status: "not_ready",
                reason: Some("draining"),
            },
        };
    }
    if !db_ok {
        return ReadinessEvaluation {
            is_ready: false,
            payload: ReadyzResponse {
                status: "not_ready",
                reason: Some("database_unavailable"),
            },
        };
    }
    ReadinessEvaluation {
        is_ready: true,
        payload: ReadyzResponse {
            status: "ready",
            reason: None,
        },
    }
}

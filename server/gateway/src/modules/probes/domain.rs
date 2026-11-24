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

/// SFU readiness state evaluated by [`evaluate_readiness`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SfuReadiness {
    Disabled,
    Healthy,
    Unhealthy,
}

/// Multi-node `ClusterBroker` readiness state evaluated by [`evaluate_readiness_with_cluster`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClusterReadiness {
    Disabled,
    Healthy,
    Unhealthy,
}

/// Evaluates readiness from draining state, database health, and optional SFU node health.
#[must_use]
#[allow(dead_code)]
pub(crate) const fn evaluate_readiness(
    is_draining: bool,
    db_ok: bool,
    sfu: SfuReadiness,
) -> ReadinessEvaluation {
    evaluate_readiness_with_cluster(is_draining, db_ok, sfu, ClusterReadiness::Disabled)
}

/// Evaluates readiness from draining state, database health, SFU health, and `ClusterBroker` health.
#[must_use]
pub(crate) const fn evaluate_readiness_with_cluster(
    is_draining: bool,
    db_ok: bool,
    sfu: SfuReadiness,
    cluster: ClusterReadiness,
) -> ReadinessEvaluation {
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
    if matches!(sfu, SfuReadiness::Unhealthy) {
        return ReadinessEvaluation {
            is_ready: false,
            payload: ReadyzResponse {
                status: "not_ready",
                reason: Some("sfu_unavailable"),
            },
        };
    }
    if matches!(cluster, ClusterReadiness::Unhealthy) {
        return ReadinessEvaluation {
            is_ready: false,
            payload: ReadyzResponse {
                status: "not_ready",
                reason: Some("cluster_broker_unavailable"),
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

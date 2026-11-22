//! Liveness (`/healthz`), readiness (`/readyz`) and loopback `OpenMetrics` (`/metrics`) types.

use serde::Serialize;

/// `OpenMetrics` / Prometheus exposition text media type.
pub(crate) const PROMETHEUS_CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// Liveness response payload (`GET /healthz`).
#[derive(Debug, Clone, Serialize)]
pub struct HealthzResponse {
    pub status: &'static str,
}

/// Readiness response payload (`GET /readyz`).
#[derive(Debug, Clone, Serialize)]
pub struct ReadyzResponse {
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

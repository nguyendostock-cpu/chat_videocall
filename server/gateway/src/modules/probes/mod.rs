//! Liveness (`/healthz`), readiness (`/readyz`) and loopback `OpenMetrics` (`/metrics`) module (`WP-02`, `US-041`).

mod domain;
mod handlers;
mod repo;
mod types;

pub use handlers::{
    ProbesState, healthz, metrics_handler, metrics_router, public_probes_router, readyz,
};
pub use repo::{
    MetricsRenderer, PgReadinessProbe, PrometheusMetricsRenderer, ReadinessProbe, RouterSfuProbe,
    SfuProbe,
};
pub use types::{HealthzResponse, ReadyzResponse};

#[cfg(test)]
mod tests;

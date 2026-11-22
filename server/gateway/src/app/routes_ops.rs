//! Operational probe routers (`/healthz`, `/readyz`) and isolated loopback `/metrics` (`WP-09`).

use axum::Router;
use axum::extract::FromRef;

use crate::modules::probes::ProbesState;
use crate::modules::{metrics_router, public_probes_router};

/// Public ingress operational probes (`/healthz`, `/readyz`).
pub fn public_ops_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    ProbesState: FromRef<S>,
{
    public_probes_router::<S>()
}

/// Internal loopback-only `OpenMetrics` exposition router (`/metrics`, `127.0.0.1:9091`).
pub fn metrics_ops_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    ProbesState: FromRef<S>,
{
    metrics_router::<S>()
}

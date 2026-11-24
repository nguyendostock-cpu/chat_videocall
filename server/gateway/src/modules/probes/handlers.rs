//! HTTP handlers and routers for `/healthz`, `/readyz` and `/metrics` (`US-041`).

use std::sync::Arc;

use axum::extract::{FromRef, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use metrics_exporter_prometheus::PrometheusHandle;
use sqlx::PgPool;

use chat_common::config::RuntimeConfigStore;

use super::domain::{
    ClusterReadiness, SfuReadiness, build_healthz_response, evaluate_readiness_with_cluster,
};
use super::repo::{
    ClusterBrokerProbe, MetricsRenderer, PgReadinessProbe, PrometheusMetricsRenderer,
    ReadinessProbe, SfuProbe,
};
use super::types::PROMETHEUS_CONTENT_TYPE;

/// Shared state for `/healthz`, `/readyz` and `/metrics` probe handlers.
#[derive(Debug, Clone)]
pub struct ProbesState {
    pub config_store: Arc<RuntimeConfigStore>,
    pub db_probe: Arc<dyn ReadinessProbe>,
    pub metrics_renderer: Arc<dyn MetricsRenderer>,
    pub sfu_enabled: bool,
    pub sfu_probe: Option<Arc<dyn SfuProbe>>,
    pub cluster_enabled: bool,
    pub cluster_probe: Option<Arc<dyn ClusterBrokerProbe>>,
}

impl ProbesState {
    /// Constructs production [`ProbesState`] backed by `PostgreSQL` and `PrometheusHandle`.
    #[must_use]
    pub fn from_pg(
        config_store: Arc<RuntimeConfigStore>,
        pool: PgPool,
        handle: PrometheusHandle,
    ) -> Self {
        Self {
            config_store,
            db_probe: Arc::new(PgReadinessProbe::new(pool)),
            metrics_renderer: Arc::new(PrometheusMetricsRenderer::new(handle)),
            sfu_enabled: false,
            sfu_probe: None,
            cluster_enabled: false,
            cluster_probe: None,
        }
    }

    /// Constructs [`ProbesState`] with injectable dependencies (ideal for unit tests).
    #[must_use]
    pub fn new(
        config_store: Arc<RuntimeConfigStore>,
        db_probe: Arc<dyn ReadinessProbe>,
        metrics_renderer: Arc<dyn MetricsRenderer>,
    ) -> Self {
        Self {
            config_store,
            db_probe,
            metrics_renderer,
            sfu_enabled: false,
            sfu_probe: None,
            cluster_enabled: false,
            cluster_probe: None,
        }
    }

    /// Attaches optional SFU readiness checking and gauge exposition (`WP-28a`).
    #[must_use]
    pub fn with_sfu(mut self, sfu_enabled: bool, sfu_probe: Option<Arc<dyn SfuProbe>>) -> Self {
        self.sfu_enabled = sfu_enabled;
        self.sfu_probe = sfu_probe;
        self
    }

    /// Attaches optional `ClusterBroker` health checking for `/readyz` (`WP-37`).
    #[must_use]
    pub fn with_cluster(
        mut self,
        cluster_enabled: bool,
        cluster_probe: Option<Arc<dyn ClusterBrokerProbe>>,
    ) -> Self {
        self.cluster_enabled = cluster_enabled;
        self.cluster_probe = cluster_probe;
        self
    }
}

/// `GET /healthz` — fast (< 50ms) event-loop liveness check.
pub async fn healthz() -> impl IntoResponse {
    (StatusCode::OK, Json(build_healthz_response()))
}

/// `GET /readyz` — readiness check verifying `!is_draining`, `PostgreSQL`, SFU, and `ClusterBroker`.
pub async fn readyz(State(state): State<ProbesState>) -> impl IntoResponse {
    let is_draining = state.config_store.load().is_draining;
    let db_ok = if is_draining {
        false
    } else {
        state.db_probe.check_database().await.is_ok()
    };
    let sfu = if !state.sfu_enabled || is_draining || !db_ok {
        SfuReadiness::Disabled
    } else if let Some(ref probe) = state.sfu_probe
        && probe.check_sfu_health().await.unwrap_or(false)
    {
        SfuReadiness::Healthy
    } else {
        SfuReadiness::Unhealthy
    };
    let cluster = if !state.cluster_enabled || is_draining || !db_ok {
        ClusterReadiness::Disabled
    } else if let Some(ref probe) = state.cluster_probe
        && probe.check_cluster_health()
    {
        ClusterReadiness::Healthy
    } else {
        ClusterReadiness::Unhealthy
    };
    let eval = evaluate_readiness_with_cluster(is_draining, db_ok, sfu, cluster);
    let status = if eval.is_ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(eval.payload))
}

/// `GET /metrics` — Prometheus `OpenMetrics` exposition (mounted exclusively on `127.0.0.1:9091`).
pub async fn metrics_handler(State(state): State<ProbesState>) -> Response {
    if state.sfu_enabled
        && let Some(ref sfu_probe) = state.sfu_probe
    {
        sfu_probe.refresh_sfu_metrics();
    }
    let body = state.metrics_renderer.render();
    let mut response = (StatusCode::OK, body).into_response();
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static(PROMETHEUS_CONTENT_TYPE),
    );
    response
}

/// Public router exposing `/healthz` and `/readyz` (safe for LB / Nginx ingress).
pub fn public_probes_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    ProbesState: FromRef<S>,
{
    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
}

/// Internal loopback-only router exposing `/metrics` (`127.0.0.1:9091` in `WP-09`).
pub fn metrics_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    ProbesState: FromRef<S>,
{
    Router::new().route("/metrics", get(metrics_handler))
}

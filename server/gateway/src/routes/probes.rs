//! Liveness (`/healthz`), readiness (`/readyz`) and loopback `OpenMetrics` (`/metrics`) routes (`WP-02`, `US-041`).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::{FromRef, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use metrics_exporter_prometheus::PrometheusHandle;
use serde::Serialize;
use sqlx::PgPool;

use chat_common::config::RuntimeConfigStore;
use chat_common::error::AppError;

/// Timeout for the `/readyz` `PostgreSQL` connectivity check.
const READYZ_DB_TIMEOUT: Duration = Duration::from_secs(2);
/// `OpenMetrics` / Prometheus exposition text media type.
const PROMETHEUS_CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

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

/// Readiness dependency probe trait (database ping in production, mockable in unit tests).
#[async_trait]
pub trait ReadinessProbe: Send + Sync + fmt::Debug {
    /// Checks whether the backing `PostgreSQL` database is reachable.
    async fn check_database(&self) -> Result<(), AppError>;
}

/// `PostgreSQL` readiness probe executing `SELECT 1` with a bounded timeout.
#[derive(Debug, Clone)]
pub struct PgReadinessProbe {
    pool: PgPool,
}

impl PgReadinessProbe {
    /// Creates a new `PostgreSQL` readiness probe.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl ReadinessProbe for PgReadinessProbe {
    async fn check_database(&self) -> Result<(), AppError> {
        let ping = sqlx::query("SELECT 1").execute(&self.pool);
        match tokio::time::timeout(READYZ_DB_TIMEOUT, ping).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(err)) => Err(AppError::Storage(Box::new(err))),
            Err(_) => Err(AppError::ExternalUnavailable {
                service: "postgres_ping_timeout",
            }),
        }
    }
}

/// Metrics renderer abstraction wrapping [`PrometheusHandle`] (or a test stub).
pub trait MetricsRenderer: Send + Sync + fmt::Debug {
    /// Renders Prometheus/OpenMetrics text format.
    fn render(&self) -> String;
}

/// Production [`MetricsRenderer`] backed by `metrics_exporter_prometheus::PrometheusHandle`.
#[derive(Clone)]
pub struct PrometheusMetricsRenderer {
    handle: PrometheusHandle,
}

impl fmt::Debug for PrometheusMetricsRenderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrometheusMetricsRenderer")
            .finish_non_exhaustive()
    }
}

impl PrometheusMetricsRenderer {
    /// Wraps a [`PrometheusHandle`] obtained from `PrometheusBuilder`.
    #[must_use]
    pub const fn new(handle: PrometheusHandle) -> Self {
        Self { handle }
    }
}

impl MetricsRenderer for PrometheusMetricsRenderer {
    fn render(&self) -> String {
        self.handle.render()
    }
}

/// Shared state for `/healthz`, `/readyz` and `/metrics` probe handlers.
#[derive(Debug, Clone)]
pub struct ProbesState {
    pub config_store: Arc<RuntimeConfigStore>,
    pub db_probe: Arc<dyn ReadinessProbe>,
    pub metrics_renderer: Arc<dyn MetricsRenderer>,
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
        }
    }
}

/// `GET /healthz` — fast (< 50ms) event-loop liveness check.
pub async fn healthz() -> impl IntoResponse {
    (StatusCode::OK, Json(HealthzResponse { status: "ok" }))
}

/// `GET /readyz` — readiness check verifying `!is_draining` and `PostgreSQL` connectivity.
pub async fn readyz(State(state): State<ProbesState>) -> impl IntoResponse {
    if state.config_store.load().is_draining {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ReadyzResponse {
                status: "not_ready",
                reason: Some("draining"),
            }),
        );
    }

    if state.db_probe.check_database().await.is_err() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ReadyzResponse {
                status: "not_ready",
                reason: Some("database_unavailable"),
            }),
        );
    }

    (
        StatusCode::OK,
        Json(ReadyzResponse {
            status: "ready",
            reason: None,
        }),
    )
}

/// `GET /metrics` — Prometheus `OpenMetrics` exposition (mounted exclusively on `127.0.0.1:9091`).
pub async fn metrics_handler(State(state): State<ProbesState>) -> Response {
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use metrics_exporter_prometheus::PrometheusBuilder;
    use serde_json::Value;
    use tower::ServiceExt as _;

    use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
    use chat_common::error::AppError;

    use super::{
        ProbesState, PrometheusMetricsRenderer, ReadinessProbe, metrics_router,
        public_probes_router,
    };

    #[derive(Debug)]
    struct MockDbProbe {
        healthy: AtomicBool,
    }

    #[async_trait]
    impl ReadinessProbe for MockDbProbe {
        async fn check_database(&self) -> Result<(), AppError> {
            if self.healthy.load(Ordering::Acquire) {
                Ok(())
            } else {
                Err(AppError::ExternalUnavailable { service: "db" })
            }
        }
    }

    #[tokio::test]
    async fn healthz_and_readyz_reflect_draining_and_db_health() {
        // Arrange
        let store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
        let db_probe = Arc::new(MockDbProbe {
            healthy: AtomicBool::new(true),
        });
        let recorder = PrometheusBuilder::new().build_recorder();
        let renderer = Arc::new(PrometheusMetricsRenderer::new(recorder.handle()));
        let state = ProbesState::new(
            Arc::clone(&store),
            Arc::clone(&db_probe) as Arc<dyn ReadinessProbe>,
            renderer,
        );
        let app = public_probes_router().with_state(state);

        // Act 1: healthy + not draining
        let res_healthz = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let res_ready_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/readyz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        // Act 2: DB down -> 503
        db_probe.healthy.store(false, Ordering::Release);
        let res_db_down = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/readyz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        // Act 3: draining -> 503 draining even if DB healthy
        db_probe.healthy.store(true, Ordering::Release);
        store.set_draining(true);
        let res_draining = app
            .oneshot(
                Request::builder()
                    .uri("/readyz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        // Assert
        assert_eq!(res_healthz.status(), StatusCode::OK);
        assert_eq!(res_ready_ok.status(), StatusCode::OK);
        assert_eq!(res_db_down.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(res_draining.status(), StatusCode::SERVICE_UNAVAILABLE);

        let drain_bytes = axum::body::to_bytes(res_draining.into_body(), 4096)
            .await
            .unwrap();
        let drain_json: Value = serde_json::from_slice(&drain_bytes).unwrap();
        assert_eq!(drain_json["reason"], "draining");
    }

    #[tokio::test]
    async fn metrics_endpoint_returns_openmetrics_text_content_type() {
        // Arrange
        let store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
        let db_probe = Arc::new(MockDbProbe {
            healthy: AtomicBool::new(true),
        });
        let recorder = PrometheusBuilder::new().build_recorder();
        let renderer = Arc::new(PrometheusMetricsRenderer::new(recorder.handle()));
        let state = ProbesState::new(store, db_probe, renderer);
        let app = metrics_router().with_state(state);

        // Act
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        // Assert
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/plain; version=0.0.4; charset=utf-8"
        );
    }
}

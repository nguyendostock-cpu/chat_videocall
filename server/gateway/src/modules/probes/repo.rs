//! Readiness database probe and Prometheus metrics renderer adapters (`US-041`).

use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use metrics_exporter_prometheus::PrometheusHandle;
use sqlx::PgPool;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

/// Timeout for the `/readyz` `PostgreSQL` connectivity check.
const READYZ_DB_TIMEOUT: Duration = Duration::from_secs(2);
const SQL_PING_DB: &str = "SELECT 1";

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
        let ping = sqlx::query(SQL_PING_DB).execute(&self.pool);
        match tokio::time::timeout(READYZ_DB_TIMEOUT, ping).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(err)) => Err(map_sqlx_error(err)),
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

/// Readiness health and `OpenMetrics` gauge exporter for the SFU media backend.
#[async_trait]
pub trait SfuProbe: Send + Sync + fmt::Debug {
    /// Returns `Ok(true)` when SFU media workers and capacity checks are healthy.
    async fn check_sfu_health(&self) -> Result<bool, AppError>;

    /// Updates Prometheus SFU gauges from the latest `SfuMetricsSnapshot`.
    fn refresh_sfu_metrics(&self);
}

/// Production [`SfuProbe`] backed directly by `chat_sfu_node::SfuRouterBackend`.
#[derive(Debug, Clone)]
pub struct RouterSfuProbe {
    backend: std::sync::Arc<chat_sfu_node::SfuRouterBackend>,
}

impl RouterSfuProbe {
    /// Creates a probe wrapper around the active SFU router backend.
    #[must_use]
    pub const fn new(backend: std::sync::Arc<chat_sfu_node::SfuRouterBackend>) -> Self {
        Self { backend }
    }
}

#[async_trait]
impl SfuProbe for RouterSfuProbe {
    async fn check_sfu_health(&self) -> Result<bool, AppError> {
        use chat_sfu_node::SfuMediaBackend as _;
        let status = self.backend.health_check().await.map_err(AppError::from)?;
        Ok(status.healthy)
    }

    fn refresh_sfu_metrics(&self) {
        if let Ok(snapshot) = self.backend.metrics_snapshot() {
            snapshot.record_gauges();
        }
    }
}

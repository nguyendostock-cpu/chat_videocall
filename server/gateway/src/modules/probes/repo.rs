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
        let _ = self.backend.metrics_snapshot();
    }
}

/// Readiness health probe for the multi-node `ClusterBroker` (`US-043`, `WP-37`).
pub trait ClusterBrokerProbe: Send + Sync + fmt::Debug {
    /// Returns `true` when the cluster broker is healthy (or standalone mode).
    fn check_cluster_health(&self) -> bool;
}

/// Production [`ClusterBrokerProbe`] backed directly by `chat_sync_engine::broker::ClusterBroker`.
#[derive(Debug, Clone)]
pub struct LiveClusterBrokerProbe {
    broker: std::sync::Arc<chat_sync_engine::broker::ClusterBroker>,
}

impl LiveClusterBrokerProbe {
    #[must_use]
    pub const fn new(broker: std::sync::Arc<chat_sync_engine::broker::ClusterBroker>) -> Self {
        Self { broker }
    }
}

impl ClusterBrokerProbe for LiveClusterBrokerProbe {
    fn check_cluster_health(&self) -> bool {
        self.broker.status().healthy
    }
}

const SQL_SELECT_CLUSTER_SHARD_MAP: &str = "\
SELECT shard_id, hash_range_start, hash_range_end, primary_dsn_key, replica_dsn_keys, status \
FROM cluster_shard_map \
ORDER BY hash_range_start ASC";

type ShardMapRow = (i16, i32, i32, String, serde_json::Value, String);

/// Loads shard ring topology from `cluster_shard_map` (`US-044`, runtime `sqlx::query_as`).
pub async fn load_cluster_shard_ranges(
    pool: &PgPool,
) -> Result<Vec<chat_sync_engine::sharding::ShardRange>, AppError> {
    use chat_sync_engine::sharding::{ShardRange, ShardStatus};

    let rows: Vec<ShardMapRow> = sqlx::query_as(SQL_SELECT_CLUSTER_SHARD_MAP)
        .fetch_all(pool)
        .await
        .map_err(map_sqlx_error)?;

    Ok(rows
        .into_iter()
        .map(
            |(shard_id, start, end, primary_dsn_key, replicas_json, status)| {
                let replica_dsn_keys = replicas_json
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                let parsed_status = match status.as_str() {
                    "MIGRATING" => ShardStatus::Migrating,
                    "READ_ONLY" => ShardStatus::ReadOnly,
                    _ => ShardStatus::Active,
                };
                ShardRange {
                    shard_id,
                    hash_range_start: u16::try_from(start.clamp(0, 65_535)).unwrap_or(0),
                    hash_range_end: u16::try_from(end.clamp(0, 65_535)).unwrap_or(65_535),
                    primary_dsn_key,
                    replica_dsn_keys,
                    status: parsed_status,
                }
            },
        )
        .collect())
}

//! `PostgreSQL` and in-memory persistence for Zero-PII `telemetry_client_events` (`US-043`, `WP-37`).

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use sqlx::PgPool;
use tokio::sync::Mutex;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::types::NormalizedTelemetryRow;

const SQL_INSERT_TELEMETRY_EVENT: &str = "\
INSERT INTO telemetry_client_events (
    recorded_at,
    event_kind,
    platform,
    app_version,
    region_hint,
    transport_mode,
    sample_rate_bps,
    crash_free,
    cold_start_ms,
    sqlite_busy_count,
    wal_size_bytes,
    fts_p95_ms,
    quic_fallback_ms,
    smart_heartbeat_secs
) VALUES (
    $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14
)";

/// Persistence boundary for anonymous `telemetry_client_events` rows (0 PII columns).
#[async_trait]
pub trait TelemetryRepository: Send + Sync + fmt::Debug {
    /// Persists a validated batch of anonymous client telemetry rows.
    async fn insert_batch(&self, rows: &[NormalizedTelemetryRow]) -> Result<usize, AppError>;
}

/// `PostgreSQL` 18 monthly-partitioned repository for `telemetry_client_events`.
#[derive(Debug, Clone)]
pub struct PgTelemetryRepository {
    pool: PgPool,
}

impl PgTelemetryRepository {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl TelemetryRepository for PgTelemetryRepository {
    async fn insert_batch(&self, rows: &[NormalizedTelemetryRow]) -> Result<usize, AppError> {
        if rows.is_empty() {
            return Ok(0);
        }
        let mut tx = self.pool.begin().await.map_err(map_sqlx_error)?;
        for row in rows {
            sqlx::query(SQL_INSERT_TELEMETRY_EVENT)
                .bind(row.recorded_at)
                .bind(row.event_kind.as_str())
                .bind(row.platform.as_str())
                .bind(&row.app_version)
                .bind(&row.region_hint)
                .bind(row.transport_mode.as_str())
                .bind(row.sample_rate_bps)
                .bind(row.crash_free)
                .bind(row.cold_start_ms)
                .bind(row.sqlite_busy_count)
                .bind(row.wal_size_bytes)
                .bind(row.fts_p95_ms)
                .bind(row.quic_fallback_ms)
                .bind(row.smart_heartbeat_secs)
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx_error)?;
        }
        tx.commit().await.map_err(map_sqlx_error)?;
        Ok(rows.len())
    }
}

/// Deterministic in-memory repository for unit testing telemetry ingestion and backpressure.
#[derive(Debug, Default, Clone)]
pub struct InMemoryTelemetryRepository {
    rows: Arc<Mutex<Vec<NormalizedTelemetryRow>>>,
}

impl InMemoryTelemetryRepository {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn snapshot(&self) -> Vec<NormalizedTelemetryRow> {
        self.rows.lock().await.clone()
    }
}

#[async_trait]
impl TelemetryRepository for InMemoryTelemetryRepository {
    async fn insert_batch(&self, rows: &[NormalizedTelemetryRow]) -> Result<usize, AppError> {
        let mut guard = self.rows.lock().await;
        guard.extend_from_slice(rows);
        Ok(rows.len())
    }
}

//! `PostgreSQL` and in-memory persistence repositories for `/api/v1/reports` (`US-006`, `WP-14`).

use std::fmt;

use async_trait::async_trait;
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::types::CreateReportParams;

const SQL_INSERT_ABUSE_REPORT: &str = "\
INSERT INTO abuse_reports (
    id, reporter_id, target_user_id, conversation_id, message_id,
    reason_code, details, status, created_at
) VALUES ($1, $2, $3, $4, $5, $6, $7, 'OPEN', $8)
RETURNING id";

/// Storage abstraction for abuse report persistence.
#[async_trait]
pub trait ReportsRepository: Send + Sync + fmt::Debug {
    /// Persists a new `OPEN` abuse report and returns its generated `report_id`.
    async fn create_report(&self, params: CreateReportParams) -> Result<Uuid, AppError>;
}

/// PostgreSQL-backed [`ReportsRepository`] using runtime `sqlx::query_as`.
#[derive(Debug, Clone)]
pub struct PgReportsRepository {
    pool: PgPool,
}

impl PgReportsRepository {
    /// Creates a new `PostgreSQL` reports repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl ReportsRepository for PgReportsRepository {
    async fn create_report(&self, params: CreateReportParams) -> Result<Uuid, AppError> {
        let (report_id,): (Uuid,) = sqlx::query_as(SQL_INSERT_ABUSE_REPORT)
            .bind(params.report_id)
            .bind(params.reporter_id)
            .bind(params.target_user_id)
            .bind(params.conversation_id)
            .bind(params.message_id)
            .bind(params.reason_code.as_str())
            .bind(params.details.as_deref())
            .bind(params.created_at)
            .fetch_one(&self.pool)
            .await
            .map_err(map_report_sqlx_error)?;

        Ok(report_id)
    }
}

/// Deterministic in-memory [`ReportsRepository`] for unit tests.
#[derive(Debug, Default)]
pub struct InMemoryReportsRepository {
    reports: Mutex<Vec<CreateReportParams>>,
}

impl InMemoryReportsRepository {
    /// Creates an empty in-memory reports repository.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a snapshot of persisted report records for test assertions.
    pub async fn records(&self) -> Vec<CreateReportParams> {
        self.reports.lock().await.clone()
    }
}

#[async_trait]
impl ReportsRepository for InMemoryReportsRepository {
    async fn create_report(&self, params: CreateReportParams) -> Result<Uuid, AppError> {
        let report_id = params.report_id;
        self.reports.lock().await.push(params);
        Ok(report_id)
    }
}

fn map_report_sqlx_error(err: sqlx::Error) -> AppError {
    if let Some(db_err) = err.as_database_error()
        && db_err.code().as_deref() == Some("23503")
    {
        return AppError::NotFound;
    }
    map_sqlx_error(err)
}

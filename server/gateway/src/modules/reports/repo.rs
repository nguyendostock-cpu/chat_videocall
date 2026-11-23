//! `PostgreSQL` and in-memory persistence repositories for `/api/v1/reports` (`US-006`, `WP-14`, `SEC-G2-M02`).

use std::collections::{HashMap, HashSet};
use std::fmt;

use async_trait::async_trait;
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::types::CreateReportParams;

const SQL_CHECK_CONVERSATION_MEMBER: &str = "\
SELECT 1 \
FROM conversation_members \
WHERE conversation_id = $1 AND user_id = $2 \
LIMIT 1";

const SQL_SELECT_MESSAGE_CONVERSATION: &str = "\
SELECT conversation_id \
FROM messages \
WHERE server_msg_id = $1 \
LIMIT 1";

const SQL_CHECK_MESSAGE_AND_MEMBER: &str = "\
SELECT 1 \
FROM messages m \
INNER JOIN conversation_members cm ON cm.conversation_id = m.conversation_id \
WHERE m.server_msg_id = $1 AND cm.user_id = $2 \
LIMIT 1";

const SQL_INSERT_ABUSE_REPORT: &str = "\
INSERT INTO abuse_reports (
    id, reporter_id, target_user_id, conversation_id, message_id,
    reason_code, details, status, created_at
) VALUES ($1, $2, $3, $4, $5, $6, $7, 'OPEN', $8)
RETURNING id";

/// Storage abstraction for abuse report persistence & membership authorization (`SEC-G2-M02`).
#[async_trait]
pub trait ReportsRepository: Send + Sync + fmt::Debug {
    /// Verifies that `reporter_id` is a valid member of the reported conversation/message scope.
    async fn verify_report_scope(
        &self,
        reporter_id: Uuid,
        conversation_id: Option<Uuid>,
        message_id: Option<Uuid>,
    ) -> Result<(), AppError>;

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
    async fn verify_report_scope(
        &self,
        reporter_id: Uuid,
        conversation_id: Option<Uuid>,
        message_id: Option<Uuid>,
    ) -> Result<(), AppError> {
        match (conversation_id, message_id) {
            (Some(cid), maybe_mid) => {
                let is_member: Option<(i32,)> = sqlx::query_as(SQL_CHECK_CONVERSATION_MEMBER)
                    .bind(cid)
                    .bind(reporter_id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(map_sqlx_error)?;
                if is_member.is_none() {
                    return Err(AppError::Forbidden);
                }
                if let Some(mid) = maybe_mid {
                    let msg_conv: Option<(Uuid,)> = sqlx::query_as(SQL_SELECT_MESSAGE_CONVERSATION)
                        .bind(mid)
                        .fetch_optional(&self.pool)
                        .await
                        .map_err(map_sqlx_error)?;
                    if let Some((actual_cid,)) = msg_conv
                        && actual_cid != cid
                    {
                        return Err(AppError::Forbidden);
                    }
                }
                Ok(())
            }
            (None, Some(mid)) => {
                let allowed: Option<(i32,)> = sqlx::query_as(SQL_CHECK_MESSAGE_AND_MEMBER)
                    .bind(mid)
                    .bind(reporter_id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(map_sqlx_error)?;
                if allowed.is_none() {
                    return Err(AppError::Forbidden);
                }
                Ok(())
            }
            (None, None) => Ok(()),
        }
    }

    async fn create_report(&self, params: CreateReportParams) -> Result<Uuid, AppError> {
        self.verify_report_scope(
            params.reporter_id,
            params.conversation_id,
            params.message_id,
        )
        .await?;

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

#[derive(Debug, Default)]
struct InMemoryReportsInner {
    reports: Vec<CreateReportParams>,
    members: HashSet<(Uuid, Uuid)>,
    messages: HashMap<Uuid, Uuid>,
}

/// Deterministic in-memory [`ReportsRepository`] for unit tests.
#[derive(Debug, Default)]
pub struct InMemoryReportsRepository {
    inner: Mutex<InMemoryReportsInner>,
}

impl InMemoryReportsRepository {
    /// Creates an empty in-memory reports repository.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `(conversation_id, user_id)` membership for `SEC-G2-M02` unit tests.
    pub async fn add_member(&self, conversation_id: Uuid, user_id: Uuid) {
        self.inner
            .lock()
            .await
            .members
            .insert((conversation_id, user_id));
    }

    /// Registers `(message_id, conversation_id)` inside the active TTL window for unit tests.
    pub async fn add_message(&self, message_id: Uuid, conversation_id: Uuid) {
        self.inner
            .lock()
            .await
            .messages
            .insert(message_id, conversation_id);
    }

    /// Returns a snapshot of persisted report records for test assertions.
    pub async fn records(&self) -> Vec<CreateReportParams> {
        self.inner.lock().await.reports.clone()
    }
}

#[async_trait]
impl ReportsRepository for InMemoryReportsRepository {
    async fn verify_report_scope(
        &self,
        reporter_id: Uuid,
        conversation_id: Option<Uuid>,
        message_id: Option<Uuid>,
    ) -> Result<(), AppError> {
        let guard = self.inner.lock().await;
        verify_in_memory_scope(&guard, reporter_id, conversation_id, message_id)
    }

    async fn create_report(&self, params: CreateReportParams) -> Result<Uuid, AppError> {
        let mut guard = self.inner.lock().await;
        verify_in_memory_scope(
            &guard,
            params.reporter_id,
            params.conversation_id,
            params.message_id,
        )?;
        let report_id = params.report_id;
        guard.reports.push(params);
        Ok(report_id)
    }
}

fn verify_in_memory_scope(
    inner: &InMemoryReportsInner,
    reporter_id: Uuid,
    conversation_id: Option<Uuid>,
    message_id: Option<Uuid>,
) -> Result<(), AppError> {
    match (conversation_id, message_id) {
        (Some(cid), maybe_mid) => {
            if !inner.members.contains(&(cid, reporter_id)) {
                return Err(AppError::Forbidden);
            }
            if let Some(mid) = maybe_mid
                && let Some(&actual_cid) = inner.messages.get(&mid)
                && actual_cid != cid
            {
                return Err(AppError::Forbidden);
            }
            Ok(())
        }
        (None, Some(mid)) => {
            let Some(&cid) = inner.messages.get(&mid) else {
                return Err(AppError::Forbidden);
            };
            if !inner.members.contains(&(cid, reporter_id)) {
                return Err(AppError::Forbidden);
            }
            Ok(())
        }
        (None, None) => Ok(()),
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

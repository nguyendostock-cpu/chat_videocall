//! `PostgreSQL` and in-memory persistence sinks for immutable `audit_logs` (`US-036`).

use std::collections::VecDeque;
use std::fmt;
use std::sync::Mutex;

use async_trait::async_trait;
use sqlx::PgPool;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::{AuditEvent, sanitize_metadata};

const SQL_INSERT_AUDIT_LOG: &str = "\
INSERT INTO audit_logs (
    actor_user_id,
    actor_device_id,
    actor_ip,
    action,
    target_type,
    target_id,
    metadata,
    created_at
) VALUES ($1, $2, NULLIF($3, '')::INET, $4, $5, $6, $7::JSONB, $8)";

/// Sink abstraction for persisting immutable audit logs (`PgPool` in production, in-memory in tests).
#[async_trait]
pub trait AuditSink: Send + Sync + fmt::Debug {
    /// Persists a single sanitized [`AuditEvent`].
    async fn record(&self, event: AuditEvent) -> Result<(), AppError>;
}

/// PostgreSQL-backed sink writing into monthly-partitioned `audit_logs`.
#[derive(Debug, Clone)]
pub struct PgAuditSink {
    pool: PgPool,
}

impl PgAuditSink {
    /// Creates a new `PostgreSQL` audit sink.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl AuditSink for PgAuditSink {
    async fn record(&self, event: AuditEvent) -> Result<(), AppError> {
        let ip_str = event.actor_ip.map(|ip| ip.to_string());
        let meta_json = serde_json::to_string(&sanitize_metadata(event.metadata))
            .map_err(|err| AppError::Internal(Box::new(err)))?;

        sqlx::query(SQL_INSERT_AUDIT_LOG)
            .bind(event.actor_user_id)
            .bind(event.actor_device_id)
            .bind(ip_str)
            .bind(event.action.as_str())
            .bind(event.target_type)
            .bind(event.target_id)
            .bind(meta_json)
            .bind(event.created_at)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx_error)?;

        Ok(())
    }
}

/// Bounded in-memory audit sink for deterministic unit tests (never unbounded in RAM).
#[derive(Debug)]
pub struct InMemoryAuditSink {
    max_entries: usize,
    events: Mutex<VecDeque<AuditEvent>>,
}

impl Default for InMemoryAuditSink {
    fn default() -> Self {
        Self::new(1_024)
    }
}

impl InMemoryAuditSink {
    /// Creates a bounded in-memory audit log sink.
    #[must_use]
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            events: Mutex::new(VecDeque::new()),
        }
    }

    /// Returns a snapshot of recorded audit events.
    #[must_use]
    pub fn snapshot(&self) -> Vec<AuditEvent> {
        let guard = match self.events.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.iter().cloned().collect()
    }
}

#[async_trait]
impl AuditSink for InMemoryAuditSink {
    async fn record(&self, mut event: AuditEvent) -> Result<(), AppError> {
        event.metadata = sanitize_metadata(event.metadata);
        let mut guard = match self.events.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.len() >= self.max_entries {
            guard.pop_front();
        }
        guard.push_back(event);
        Ok(())
    }
}

/// No-op audit sink for isolated route tests that do not inspect audit records.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopAuditSink;

#[async_trait]
impl AuditSink for NoopAuditSink {
    async fn record(&self, _event: AuditEvent) -> Result<(), AppError> {
        Ok(())
    }
}

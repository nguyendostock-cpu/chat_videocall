//! Isolated `PostgreSQL` (`sqlx::query_as`) and in-memory repositories for push device lookup and
//! bidirectional `user_blocks` enforcement (`WP-15`, `US-006` AC#1).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use sqlx::{FromRow, PgPool};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::Redacted;
use chat_sync_engine::map_sqlx_error;

use crate::modules::blocks::UserBlockChecker;

use super::types::{DevicePlatform, PushDeviceTarget};

/// SQL: Fetch all active (non-revoked) devices with at least one push token for a user.
pub const SQL_LIST_ACTIVE_PUSH_DEVICES: &str = "\
SELECT id, user_id, platform, push_token, voip_push_token \
FROM user_devices \
WHERE user_id = $1 \
  AND revoked_at IS NULL \
  AND (push_token IS NOT NULL OR voip_push_token IS NOT NULL) \
ORDER BY last_seen_at DESC, id ASC \
LIMIT 32";

/// SQL: Fetch active user display name for Zero-PII caller metadata.
pub const SQL_GET_USER_DISPLAY_NAME: &str = "\
SELECT display_name \
FROM users \
WHERE id = $1 AND status <> 'DELETED'";

/// SQL: Bidirectional `user_blocks` check (`US-006` AC#1).
pub const SQL_IS_BLOCKED_EITHER_WAY: &str = "\
SELECT 1 \
FROM user_blocks \
WHERE (blocker_id = $1 AND blocked_id = $2) \
   OR (blocker_id = $2 AND blocked_id = $1) \
LIMIT 1";

/// Port trait resolving active push target devices and caller display names.
#[async_trait]
pub trait PushTargetLookup: Send + Sync + fmt::Debug {
    /// Lists all active devices with push tokens for `user_id`.
    async fn list_active_push_devices(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<PushDeviceTarget>, AppError>;

    /// Looks up the active display name for `user_id` (`None` if deleted or unknown).
    async fn get_user_display_name(&self, user_id: Uuid) -> Result<Option<String>, AppError>;
}

/// Port trait checking bidirectional `user_blocks` before any PushKit/FCM dispatch (`US-006`).
#[async_trait]
pub trait BlockCheckPort: Send + Sync + fmt::Debug {
    /// Returns `true` when `user_a` blocked `user_b` OR `user_b` blocked `user_a`.
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError>;
}

/// Adapter bridging the existing VSA [`UserBlockChecker`] facade into [`BlockCheckPort`].
#[derive(Debug, Clone)]
pub struct UserBlockCheckerAdapter {
    checker: Arc<dyn UserBlockChecker>,
}

impl UserBlockCheckerAdapter {
    /// Wraps a gateway [`UserBlockChecker`] implementation.
    #[must_use]
    pub fn new(checker: Arc<dyn UserBlockChecker>) -> Self {
        Self { checker }
    }
}

#[async_trait]
impl BlockCheckPort for UserBlockCheckerAdapter {
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError> {
        self.checker.is_blocked_either_way(user_a, user_b).await
    }
}

#[derive(FromRow)]
struct PushDeviceRow {
    id: Uuid,
    user_id: Uuid,
    platform: String,
    push_token: Option<String>,
    voip_push_token: Option<String>,
}

/// `PostgreSQL` 18 runtime repository implementing [`PushTargetLookup`] and [`BlockCheckPort`].
#[derive(Debug, Clone)]
pub struct PgPushRepository {
    pool: PgPool,
}

impl PgPushRepository {
    /// Creates a new `PostgreSQL` push repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl PushTargetLookup for PgPushRepository {
    async fn list_active_push_devices(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<PushDeviceTarget>, AppError> {
        let rows: Vec<PushDeviceRow> = sqlx::query_as(SQL_LIST_ACTIVE_PUSH_DEVICES)
            .bind(user_id)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx_error)?;

        let mut targets = Vec::with_capacity(rows.len());
        for row in rows {
            let platform = DevicePlatform::from_db_str(&row.platform)?;
            targets.push(PushDeviceTarget {
                device_id: row.id,
                user_id: row.user_id,
                platform,
                push_token: row.push_token.map(Redacted::new),
                voip_push_token: row.voip_push_token.map(Redacted::new),
            });
        }
        Ok(targets)
    }

    async fn get_user_display_name(&self, user_id: Uuid) -> Result<Option<String>, AppError> {
        let row: Option<(String,)> = sqlx::query_as(SQL_GET_USER_DISPLAY_NAME)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(row.map(|(name,)| name))
    }
}

#[async_trait]
impl BlockCheckPort for PgPushRepository {
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError> {
        if user_a == user_b {
            return Ok(false);
        }
        let row: Option<(i32,)> = sqlx::query_as(SQL_IS_BLOCKED_EITHER_WAY)
            .bind(user_a)
            .bind(user_b)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(row.is_some())
    }
}

#[derive(Debug, Default)]
struct InMemoryPushInner {
    devices: HashMap<Uuid, Vec<PushDeviceTarget>>,
    display_names: HashMap<Uuid, String>,
    blocks: HashSet<(Uuid, Uuid)>,
    fail_block_lookup: bool,
}

/// Deterministic in-memory implementation of [`PushTargetLookup`] and [`BlockCheckPort`] for tests.
#[derive(Debug, Default)]
pub struct InMemoryPushRepository {
    inner: Mutex<InMemoryPushInner>,
}

impl InMemoryPushRepository {
    /// Creates an empty in-memory push repository.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an active push device for `target.user_id`.
    pub async fn register_device(&self, target: PushDeviceTarget) {
        let mut guard = self.inner.lock().await;
        guard
            .devices
            .entry(target.user_id)
            .or_default()
            .push(target);
    }

    /// Sets the display name for `user_id`.
    pub async fn set_display_name(&self, user_id: Uuid, name: impl Into<String>) {
        let mut guard = self.inner.lock().await;
        guard.display_names.insert(user_id, name.into());
    }

    /// Adds a directional block `(blocker_user_id, target_user_id)` enforced bidirectionally on lookup.
    pub async fn add_block(&self, blocker_user_id: Uuid, target_user_id: Uuid) {
        let mut guard = self.inner.lock().await;
        guard.blocks.insert((blocker_user_id, target_user_id));
    }

    /// Simulates a database outage on `is_blocked_either_way` to verify fail-closed safety.
    pub async fn set_fail_block_lookup(&self, fail: bool) {
        let mut guard = self.inner.lock().await;
        guard.fail_block_lookup = fail;
    }
}

#[async_trait]
impl PushTargetLookup for InMemoryPushRepository {
    async fn list_active_push_devices(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<PushDeviceTarget>, AppError> {
        let guard = self.inner.lock().await;
        Ok(guard.devices.get(&user_id).cloned().unwrap_or_default())
    }

    async fn get_user_display_name(&self, user_id: Uuid) -> Result<Option<String>, AppError> {
        let guard = self.inner.lock().await;
        Ok(guard.display_names.get(&user_id).cloned())
    }
}

#[async_trait]
impl BlockCheckPort for InMemoryPushRepository {
    async fn is_blocked_either_way(&self, user_a: Uuid, user_b: Uuid) -> Result<bool, AppError> {
        let guard = self.inner.lock().await;
        if guard.fail_block_lookup {
            return Err(AppError::Storage(Box::new(std::io::Error::other(
                "simulated block lookup error",
            ))));
        }
        if user_a == user_b {
            return Ok(false);
        }
        Ok(guard.blocks.contains(&(user_a, user_b)) || guard.blocks.contains(&(user_b, user_a)))
    }
}

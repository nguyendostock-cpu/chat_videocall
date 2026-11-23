//! Persistence & test adapters verifying third-party call invitees (`user_blocks` & active status).

use std::collections::{HashMap, HashSet};
use std::fmt;

use async_trait::async_trait;
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::repo::SQL_IS_BLOCKED_EITHER_WAY;

const SQL_SELECT_ACTIVE_DISPLAY_NAME: &str = "\
SELECT display_name \
FROM users \
WHERE id = $1 AND status <> 'DELETED'";

const SQL_CHECK_ACTIVE_USER: &str = "\
SELECT 1 \
FROM users \
WHERE id = $1 AND status <> 'DELETED'";

/// Port verifying invited third-party users exist and have no bidirectional `user_blocks`
/// against any existing participant of the P2P call.
#[async_trait]
pub trait SfuInviteChecker: Send + Sync + fmt::Debug {
    /// Validates `invitees` against `existing_participants` and returns `initiator_id`'s
    /// display name for push notification delivery.
    async fn verify_third_party_invites(
        &self,
        initiator_id: Uuid,
        existing_participants: &[Uuid],
        invitees: &[Uuid],
    ) -> Result<String, AppError>;
}

/// PostgreSQL-backed [`SfuInviteChecker`] using runtime `sqlx::query_as` (`SQLX_OFFLINE`-safe).
#[derive(Debug, Clone)]
pub struct PgSfuInviteChecker {
    pool: PgPool,
}

impl PgSfuInviteChecker {
    /// Creates a `PostgreSQL` third-party invite checker.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SfuInviteChecker for PgSfuInviteChecker {
    async fn verify_third_party_invites(
        &self,
        initiator_id: Uuid,
        existing_participants: &[Uuid],
        invitees: &[Uuid],
    ) -> Result<String, AppError> {
        let initiator_name: Option<(String,)> = sqlx::query_as(SQL_SELECT_ACTIVE_DISPLAY_NAME)
            .bind(initiator_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        let Some((display_name,)) = initiator_name else {
            return Err(AppError::Forbidden);
        };

        for &invitee in invitees {
            let exists: Option<(i32,)> = sqlx::query_as(SQL_CHECK_ACTIVE_USER)
                .bind(invitee)
                .fetch_optional(&self.pool)
                .await
                .map_err(map_sqlx_error)?;
            if exists.is_none() {
                return Err(AppError::NotFound);
            }
            for &participant in existing_participants {
                let blocked: Option<(i32,)> = sqlx::query_as(SQL_IS_BLOCKED_EITHER_WAY)
                    .bind(participant)
                    .bind(invitee)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(map_sqlx_error)?;
                if blocked.is_some() {
                    return Err(AppError::Forbidden);
                }
            }
        }
        Ok(display_name)
    }
}

/// Deterministic in-memory [`SfuInviteChecker`] for unit tests.
#[derive(Debug, Default)]
pub struct InMemorySfuInviteChecker {
    users: Mutex<HashMap<Uuid, String>>,
    blocks: Mutex<HashSet<(Uuid, Uuid)>>,
}

impl InMemorySfuInviteChecker {
    /// Creates an empty in-memory invite checker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an active user and display name for invite validation tests.
    pub async fn register_user(&self, user_id: Uuid, display_name: &str) {
        self.users
            .lock()
            .await
            .insert(user_id, display_name.to_owned());
    }

    /// Adds a user block entry between `source_user` and `target_user`.
    pub async fn add_block(&self, source_user: Uuid, target_user: Uuid) {
        self.blocks.lock().await.insert((source_user, target_user));
    }
}

#[async_trait]
impl SfuInviteChecker for InMemorySfuInviteChecker {
    async fn verify_third_party_invites(
        &self,
        initiator_id: Uuid,
        existing_participants: &[Uuid],
        invitees: &[Uuid],
    ) -> Result<String, AppError> {
        let users = self.users.lock().await;
        let display_name = users
            .get(&initiator_id)
            .cloned()
            .unwrap_or_else(|| "Caller".to_owned());
        for &invitee in invitees {
            if !users.is_empty() && !users.contains_key(&invitee) {
                return Err(AppError::NotFound);
            }
        }
        drop(users);

        let blocks = self.blocks.lock().await;
        for &invitee in invitees {
            for &participant in existing_participants {
                if blocks.contains(&(participant, invitee))
                    || blocks.contains(&(invitee, participant))
                {
                    return Err(AppError::Forbidden);
                }
            }
        }
        Ok(display_name)
    }
}

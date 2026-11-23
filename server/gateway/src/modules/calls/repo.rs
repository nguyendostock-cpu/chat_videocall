//! `PostgreSQL` and in-memory `conversation_members` authorization for SFU call tokens (`US-025`, `WP-24`).

use std::collections::HashMap;
use std::fmt;

use async_trait::async_trait;
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::types::CallMembershipInfo;

/// SQL: Verify `(conversation_id, user_id)` exists in `conversation_members` (runtime `sqlx::query_as`).
pub const SQL_CHECK_CALL_CONVERSATION_MEMBER: &str = "\
SELECT c.conv_type \
FROM conversation_members cm \
INNER JOIN conversations c ON c.id = cm.conversation_id \
WHERE cm.conversation_id = $1 AND cm.user_id = $2";

/// Repository port verifying `conversation_members` authorization before minting SFU join tokens.
#[async_trait]
pub trait CallMembershipChecker: Send + Sync + fmt::Debug {
    /// Returns [`CallMembershipInfo`] if `user_id` is a current member of `conversation_id`,
    /// or `AppError::Forbidden` (`403 FORBIDDEN`) otherwise.
    async fn verify_conversation_member(
        &self,
        user_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<CallMembershipInfo, AppError>;
}

/// PostgreSQL-backed [`CallMembershipChecker`] using runtime `sqlx::query_as` (`SQLX_OFFLINE`-safe).
#[derive(Debug, Clone)]
pub struct PgCallMembershipChecker {
    pool: PgPool,
}

impl PgCallMembershipChecker {
    /// Creates a new `PostgreSQL` call membership checker.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl CallMembershipChecker for PgCallMembershipChecker {
    async fn verify_conversation_member(
        &self,
        user_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<CallMembershipInfo, AppError> {
        let row: Option<(String,)> = sqlx::query_as(SQL_CHECK_CALL_CONVERSATION_MEMBER)
            .bind(conversation_id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;

        let Some((conv_type,)) = row else {
            return Err(AppError::Forbidden);
        };
        Ok(CallMembershipInfo {
            conversation_id,
            conv_type,
        })
    }
}

/// Deterministic in-memory [`CallMembershipChecker`] for unit tests.
#[derive(Debug, Default)]
pub struct InMemoryCallMembershipChecker {
    members: Mutex<HashMap<(Uuid, Uuid), String>>,
}

impl InMemoryCallMembershipChecker {
    /// Creates an empty in-memory call membership checker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `(conversation_id, user_id)` with conversation type (`"DIRECT"` or `"GROUP"`).
    pub async fn add_member(&self, conversation_id: Uuid, user_id: Uuid, conv_type: &str) {
        self.members
            .lock()
            .await
            .insert((conversation_id, user_id), conv_type.to_owned());
    }
}

#[async_trait]
impl CallMembershipChecker for InMemoryCallMembershipChecker {
    async fn verify_conversation_member(
        &self,
        user_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<CallMembershipInfo, AppError> {
        let conv_type = self
            .members
            .lock()
            .await
            .get(&(conversation_id, user_id))
            .cloned()
            .ok_or(AppError::Forbidden)?;

        Ok(CallMembershipInfo {
            conversation_id,
            conv_type,
        })
    }
}

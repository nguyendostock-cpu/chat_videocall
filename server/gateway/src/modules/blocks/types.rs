//! Request/response DTOs and Parse-Don't-Validate target types for `/api/v1/users/blocks` (`G1-D3`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use chat_common::error::AppError;

/// Single blocked user entry returned by `GET /api/v1/users/blocks` (`api-design.md` §3.2 C).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct BlockedUserDto {
    pub user_id: Uuid,
    pub username: String,
    pub display_name: String,
    pub blocked_at: DateTime<Utc>,
}

/// Response payload for `GET /api/v1/users/blocks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListBlockedUsersResponse {
    pub blocked_users: Vec<BlockedUserDto>,
}

/// Request payload for `POST /api/v1/users/blocks`.
#[derive(Debug, Clone, Deserialize)]
pub struct BlockUserRequest {
    pub blocked_user_id: Uuid,
}

/// Response payload for `POST /api/v1/users/blocks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockUserResponse {
    pub blocked_user_id: Uuid,
    pub blocked_at: DateTime<Utc>,
}

/// Minimal user directory record stored inside [`super::InMemoryBlocksRepository`].
#[derive(Debug, Clone)]
pub struct InMemoryBlockUser {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
}

/// Validated non-nil, non-self target user ID for block/unblock commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlockTargetUserId(Uuid);

impl BlockTargetUserId {
    /// Parses a target user ID ensuring it is neither nil nor the actor themselves.
    pub(crate) fn parse(actor_id: Uuid, target_id: Uuid, verb: &str) -> Result<Self, AppError> {
        if target_id.is_nil() || target_id == actor_id {
            return Err(AppError::InvalidInput {
                message: format!("Cannot {verb} yourself or a nil user ID"),
            });
        }
        Ok(Self(target_id))
    }

    #[must_use]
    pub(crate) const fn into_inner(self) -> Uuid {
        self.0
    }
}

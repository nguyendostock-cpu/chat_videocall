//! Request/response DTOs and Parse-Don't-Validate domain types for `/api/v1/users/*` (`US-005`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use chat_common::error::AppError;

/// Maximum display name character count.
const MAX_DISPLAY_NAME_CHARS: usize = 64;
/// Maximum username search query byte length.
const MAX_USERNAME_QUERY_LEN: usize = 32;
/// Default page size for username search.
const DEFAULT_SEARCH_LIMIT: u32 = 20;
/// Maximum page size for username search.
const MAX_SEARCH_LIMIT: u32 = 50;

/// Full authenticated user profile (`GET/PATCH /api/v1/users/me`).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct UserProfileDto {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub display_name: String,
    pub avatar_media_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// Public search result item (`GET /api/v1/users/search`) — intentionally omits email (Zero-PII).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct UserSearchItemDto {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub avatar_media_id: Option<Uuid>,
}

/// Response payload for `GET /api/v1/users/search`.
#[derive(Debug, Clone, Serialize)]
pub struct SearchUsersResponse {
    pub users: Vec<UserSearchItemDto>,
}

/// Request payload for `PATCH /api/v1/users/me`.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: Option<String>,
    pub avatar_media_id: Option<Uuid>,
}

/// Query parameters for `GET /api/v1/users/search`.
#[derive(Debug, Clone, Deserialize)]
pub struct SearchUsersQuery {
    pub username: String,
    pub limit: Option<u32>,
}

/// Validated profile patch ensuring at least one field is present and `display_name` is bounded.
#[derive(Debug, Clone)]
pub(crate) struct ValidatedProfileUpdate {
    pub(crate) display_name: Option<String>,
    pub(crate) avatar_media_id: Option<Uuid>,
}

impl ValidatedProfileUpdate {
    /// Parses and validates a raw [`UpdateProfileRequest`] at the HTTP boundary.
    pub(crate) fn parse(req: UpdateProfileRequest) -> Result<Self, AppError> {
        let display_name = match req.display_name {
            Some(raw) => {
                let trimmed = raw.trim().to_owned();
                if trimmed.is_empty() || trimmed.chars().count() > MAX_DISPLAY_NAME_CHARS {
                    return Err(AppError::InvalidInput {
                        message: "display_name must be 1..=64 characters".to_owned(),
                    });
                }
                Some(trimmed)
            }
            None => None,
        };

        if display_name.is_none() && req.avatar_media_id.is_none() {
            return Err(AppError::InvalidInput {
                message: "at least one profile field must be provided".to_owned(),
            });
        }

        Ok(Self {
            display_name,
            avatar_media_id: req.avatar_media_id,
        })
    }
}

/// Validated username search query with clamped page limit.
#[derive(Debug, Clone)]
pub(crate) struct ValidatedSearchQuery {
    pub(crate) username: String,
    pub(crate) limit: i64,
}

impl ValidatedSearchQuery {
    /// Parses and clamps a raw [`SearchUsersQuery`] at the HTTP boundary.
    pub(crate) fn parse(query: &SearchUsersQuery) -> Result<Self, AppError> {
        let trimmed = query.username.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_USERNAME_QUERY_LEN {
            return Err(AppError::InvalidInput {
                message: "username search query must be 1..=32 characters".to_owned(),
            });
        }
        let limit = i64::from(
            query
                .limit
                .unwrap_or(DEFAULT_SEARCH_LIMIT)
                .clamp(1, MAX_SEARCH_LIMIT),
        );
        Ok(Self {
            username: trimmed.to_owned(),
            limit,
        })
    }
}

//! Request/response DTOs and Parse-Don't-Validate inputs for `/api/v1/invites/*` (`US-005`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use chat_common::error::AppError;

/// Allowed invite types matching `chk_conversation_invites_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InviteType {
    DirectContact,
    GroupJoin,
}

impl InviteType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DirectContact => "DIRECT_CONTACT",
            Self::GroupJoin => "GROUP_JOIN",
        }
    }
}

/// Request payload for `POST /api/v1/invites`.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateInviteRequest {
    pub invite_type: InviteType,
    pub conversation_id: Option<Uuid>,
    pub max_uses: Option<i32>,
    pub expires_in_hours: u32,
}

/// Response payload for `POST /api/v1/invites`.
#[derive(Debug, Clone, Serialize)]
pub struct CreateInviteResponse {
    pub code: String,
    pub invite_type: InviteType,
    pub conversation_id: Option<Uuid>,
    pub expires_at: DateTime<Utc>,
}

/// Response payload for `POST /api/v1/invites/{code}/redeem`.
#[derive(Debug, Clone, Serialize)]
pub struct RedeemInviteResponse {
    pub conversation_id: Uuid,
    pub conv_type: String,
}

/// Outcome of redeeming an invite inside a database transaction.
#[derive(Debug, Clone)]
pub struct RedeemOutcome {
    pub conversation_id: Uuid,
    pub conv_type: String,
    pub newly_joined_group: bool,
}

/// Validated invite creation command parsed at the HTTP boundary.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ValidatedCreateInvite {
    pub(crate) invite_type: InviteType,
    pub(crate) conversation_id: Option<Uuid>,
    pub(crate) max_uses: Option<i32>,
    pub(crate) expires_in_hours: u32,
}

impl ValidatedCreateInvite {
    /// Parses and enforces invariants on [`CreateInviteRequest`].
    pub(crate) fn parse(body: &CreateInviteRequest) -> Result<Self, AppError> {
        if !(1..=720).contains(&body.expires_in_hours) {
            return Err(AppError::InvalidInput {
                message: "expires_in_hours must be within 1..=720".to_owned(),
            });
        }
        if let Some(max_uses) = body.max_uses
            && !(1..=10_000).contains(&max_uses)
        {
            return Err(AppError::InvalidInput {
                message: "max_uses must be within 1..=10000".to_owned(),
            });
        }
        match body.invite_type {
            InviteType::DirectContact if body.conversation_id.is_some() => {
                return Err(AppError::InvalidInput {
                    message: "DIRECT_CONTACT invites must not specify conversation_id".to_owned(),
                });
            }
            InviteType::GroupJoin if body.conversation_id.is_none() => {
                return Err(AppError::InvalidInput {
                    message: "GROUP_JOIN invites require conversation_id".to_owned(),
                });
            }
            _ => {}
        }
        Ok(Self {
            invite_type: body.invite_type,
            conversation_id: body.conversation_id,
            max_uses: body.max_uses,
            expires_in_hours: body.expires_in_hours,
        })
    }
}

/// Validated, trimmed invite code (`1..=32` bytes).
#[derive(Debug, Clone)]
pub(crate) struct ValidatedInviteCode(String);

impl ValidatedInviteCode {
    /// Parses a raw invite code path parameter.
    pub(crate) fn parse(raw: &str) -> Result<Self, AppError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 32 {
            return Err(AppError::InvalidInput {
                message: "invalid invite code format".to_owned(),
            });
        }
        Ok(Self(trimmed.to_owned()))
    }

    #[must_use]
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

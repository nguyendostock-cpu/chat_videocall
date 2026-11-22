//! DTOs, constants and Parse-Don't-Validate inputs for `/api/v1/conversations*` (`WP-06`, `US-004`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

use super::domain::{dedup_non_nil_uuids, validate_group_title};

/// Maximum title length matching `conversations.title VARCHAR(120)`.
pub const MAX_GROUP_TITLE_CHARS: usize = 120;
/// Maximum members allowed in a group conversation.
pub const MAX_GROUP_MEMBERS: usize = 500;
/// Maximum members added in a single `POST /conversations/{id}/members` call.
pub const MAX_ADD_MEMBERS_BATCH: usize = 50;

/// Conversation kind matching `chk_conversations_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConversationTypeDto {
    Direct,
    Group,
}

impl ConversationTypeDto {
    /// Canonical database string (`DIRECT` | `GROUP`).
    #[must_use]
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Direct => "DIRECT",
            Self::Group => "GROUP",
        }
    }

    /// Parses from database `conversations.conv_type`.
    pub fn from_db_str(raw: &str) -> Result<Self, AppError> {
        match raw {
            "DIRECT" => Ok(Self::Direct),
            "GROUP" => Ok(Self::Group),
            _ => Err(AppError::InvalidInput {
                message: format!("unsupported conv_type: {raw}"),
            }),
        }
    }
}

/// Group RBAC role matching `chk_conversation_members_role`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MemberRoleDto {
    Owner,
    Admin,
    Member,
}

impl MemberRoleDto {
    /// Canonical database string (`OWNER` | `ADMIN` | `MEMBER`).
    #[must_use]
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Owner => "OWNER",
            Self::Admin => "ADMIN",
            Self::Member => "MEMBER",
        }
    }

    /// Parses from database `conversation_members.role`.
    pub fn from_db_str(raw: &str) -> Result<Self, AppError> {
        match raw {
            "OWNER" => Ok(Self::Owner),
            "ADMIN" => Ok(Self::Admin),
            "MEMBER" => Ok(Self::Member),
            _ => Err(AppError::InvalidInput {
                message: format!("unsupported member role: {raw}"),
            }),
        }
    }

    /// Converts into Protobuf `chat.v1.MemberRole`.
    #[must_use]
    pub const fn to_proto(self) -> proto::MemberRole {
        match self {
            Self::Owner => proto::MemberRole::Owner,
            Self::Admin => proto::MemberRole::Admin,
            Self::Member => proto::MemberRole::Member,
        }
    }
}

/// Summary row returned by `GET /api/v1/conversations` and `POST`/`PATCH /api/v1/conversations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConversationSummaryDto {
    pub id: Uuid,
    pub conv_type: ConversationTypeDto,
    pub title: Option<String>,
    pub avatar_media_id: Option<Uuid>,
    pub my_role: MemberRoleDto,
    pub head_seq_id: i64,
    pub timeline_epoch: i32,
    pub last_message_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Member detail item embedded in [`ConversationDetailDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MemberItemDto {
    pub user_id: Uuid,
    pub username: String,
    pub display_name: String,
    pub avatar_media_id: Option<Uuid>,
    pub role: MemberRoleDto,
    pub joined_at: DateTime<Utc>,
}

/// Full conversation details returned by `GET /api/v1/conversations/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConversationDetailDto {
    pub id: Uuid,
    pub conv_type: ConversationTypeDto,
    pub title: Option<String>,
    pub avatar_media_id: Option<Uuid>,
    pub head_seq_id: i64,
    pub timeline_epoch: i32,
    pub last_message_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub members: Vec<MemberItemDto>,
}

/// Query parameters for `GET /api/v1/conversations`.
#[derive(Debug, Clone, Deserialize)]
pub struct ListConversationsQuery {
    pub cursor: Option<DateTime<Utc>>,
    pub limit: Option<u32>,
}

/// Response payload for `GET /api/v1/conversations`.
#[derive(Debug, Clone, Serialize)]
pub struct ListConversationsResponse {
    pub conversations: Vec<ConversationSummaryDto>,
    pub next_cursor: Option<DateTime<Utc>>,
}

/// Request payload for `POST /api/v1/conversations`.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateConversationRequest {
    pub conv_type: ConversationTypeDto,
    pub title: Option<String>,
    #[serde(default)]
    pub member_user_ids: Vec<Uuid>,
}

/// Request payload for `PATCH /api/v1/conversations/{conversation_id}`.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateConversationRequest {
    pub title: Option<String>,
    pub avatar_media_id: Option<Uuid>,
}

/// Request payload for `POST /api/v1/conversations/{conversation_id}/members`.
#[derive(Debug, Clone, Deserialize)]
pub struct AddMembersRequest {
    pub user_ids: Vec<Uuid>,
}

/// Request payload for `PATCH /api/v1/conversations/{conversation_id}/members/{user_id}`.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateMemberRoleRequest {
    pub role: MemberRoleDto,
}

/// Query parameters for `DELETE /api/v1/conversations/{conversation_id}/members/{user_id}`.
#[derive(Debug, Clone, Deserialize)]
pub struct RemoveMemberQuery {
    pub successor_user_id: Option<Uuid>,
}

/// Sequenced `ConversationEvent` + `MessageItem` (`SYSTEM_GROUP`) emitted strictly post-COMMIT.
#[derive(Debug, Clone, PartialEq)]
pub struct EmittedSystemEvent {
    pub event: proto::ConversationEvent,
    pub message: proto::MessageItem,
    pub notify_user_ids: Vec<Uuid>,
}

/// Result of creating (or returning existing 1-1) conversation.
#[derive(Debug, Clone)]
pub struct CreateConversationOutcome {
    pub conversation: ConversationSummaryDto,
    pub created: bool,
    pub events: Vec<EmittedSystemEvent>,
}

/// Result of updating group metadata or members.
#[derive(Debug, Clone)]
pub struct MutateConversationOutcome {
    pub detail: ConversationDetailDto,
    pub events: Vec<EmittedSystemEvent>,
}

/// Validated creation command parsed at the HTTP boundary (`Parse, Don't Validate`).
#[derive(Debug, Clone)]
pub(crate) enum ValidatedCreateConversation {
    Direct { peer_id: Uuid },
    Group { title: String, others: Vec<Uuid> },
}

impl ValidatedCreateConversation {
    pub(crate) fn parse(
        creator_id: Uuid,
        body: &CreateConversationRequest,
    ) -> Result<Self, AppError> {
        let others = dedup_non_nil_uuids(&body.member_user_ids, Some(creator_id))?;
        match body.conv_type {
            ConversationTypeDto::Direct => {
                if others.len() != 1 {
                    return Err(AppError::InvalidInput {
                        message: "DIRECT conversation requires exactly one distinct peer user_id"
                            .to_owned(),
                    });
                }
                let Some(&peer_id) = others.first() else {
                    return Err(AppError::InvalidInput {
                        message: "missing peer user_id".to_owned(),
                    });
                };
                Ok(Self::Direct { peer_id })
            }
            ConversationTypeDto::Group => {
                let raw_title = body
                    .title
                    .as_deref()
                    .ok_or_else(|| AppError::InvalidInput {
                        message: "GROUP conversation requires a non-empty title".to_owned(),
                    })?;
                let title = validate_group_title(raw_title)?;
                if others.len().saturating_add(1) > MAX_GROUP_MEMBERS {
                    return Err(AppError::InvalidInput {
                        message: format!("Group exceeds maximum {MAX_GROUP_MEMBERS} members"),
                    });
                }
                Ok(Self::Group { title, others })
            }
        }
    }
}

/// Validated group metadata update payload.
#[derive(Debug, Clone)]
pub(crate) struct ValidatedUpdateGroup {
    pub(crate) title: Option<String>,
    pub(crate) avatar_media_id: Option<Uuid>,
}

impl ValidatedUpdateGroup {
    pub(crate) fn parse(body: &UpdateConversationRequest) -> Result<Self, AppError> {
        let title = match body.title.as_deref() {
            Some(raw) => Some(validate_group_title(raw)?),
            None => None,
        };
        if title.is_none() && body.avatar_media_id.is_none() {
            return Err(AppError::InvalidInput {
                message: "At least one of title or avatar_media_id must be provided".to_owned(),
            });
        }
        Ok(Self {
            title,
            avatar_media_id: body.avatar_media_id,
        })
    }
}

/// Validated non-empty bounded batch of member UUIDs to add.
#[derive(Debug, Clone)]
pub(crate) struct ValidatedAddMembers(pub(crate) Vec<Uuid>);

impl ValidatedAddMembers {
    pub(crate) fn parse(body: &AddMembersRequest) -> Result<Self, AppError> {
        let unique_ids = dedup_non_nil_uuids(&body.user_ids, None)?;
        if unique_ids.is_empty() || unique_ids.len() > MAX_ADD_MEMBERS_BATCH {
            return Err(AppError::InvalidInput {
                message: format!("user_ids must contain 1..={MAX_ADD_MEMBERS_BATCH} valid UUIDs"),
            });
        }
        Ok(Self(unique_ids))
    }
}

//! Direct/Group conversation CRUD, anti-IDOR guards, RBAC (`OWNER`/`ADMIN`/`MEMBER`),
//! atomic `OWNER` transfer, and `SYSTEM_GROUP` `ConversationEvent` sequencing (`WP-06`, `US-004`).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::{FromRef, Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use tokio::sync::Mutex;
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker};
use chat_sync_engine::seq_allocator::MessageKind;

use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::routes::blocks::{UserBlockChecker, is_blocked_between_pg};
use crate::routes::invites::canonical_direct_pair_key;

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

/// Persistence boundary for `/api/v1/conversations*`.
#[async_trait]
pub trait ConversationsRepository: Send + Sync + fmt::Debug {
    /// Lists conversations where `user_id` is a member, ordered by activity DESC.
    async fn list_for_user(
        &self,
        user_id: Uuid,
        cursor: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<(Vec<ConversationSummaryDto>, Option<DateTime<Utc>>), AppError>;

    /// Creates or reuses a 1-1 `DIRECT` conversation after enforcing bidirectional `user_blocks`.
    async fn create_direct(
        &self,
        creator_id: Uuid,
        peer_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError>;

    /// Creates a `GROUP` conversation (`creator_id` = `OWNER`), allocating a `CREATED` system event.
    async fn create_group(
        &self,
        creator_id: Uuid,
        title: &str,
        other_member_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError>;

    /// Fetches conversation details + member list only if `caller_id` is a member (else `403`).
    async fn get_detail(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<ConversationDetailDto, AppError>;

    /// Updates group `title` / `avatar_media_id` (`OWNER`/`ADMIN` only) and emits `UPDATED` event.
    async fn update_group(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        title: Option<&str>,
        avatar_media_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError>;

    /// Adds members to a group (`OWNER`/`ADMIN` only) and emits `MEMBER_ADDED` events.
    async fn add_members(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        user_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError>;

    /// Updates a member's role (`OWNER` only). Promoting a target to `OWNER` atomically demotes
    /// the previous `OWNER` to `ADMIN`.
    async fn update_member_role(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        new_role: MemberRoleDto,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError>;

    /// Removes a member or processes self-leave (`OWNER` leaving while other members remain
    /// requires `successor_user_id`, else `409 CONFLICT`).
    async fn remove_member(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        successor_user_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<Vec<EmittedSystemEvent>, AppError>;
}

#[derive(Debug, FromRow)]
struct ConvSummaryRow {
    id: Uuid,
    conv_type: String,
    title: Option<String>,
    avatar_media_id: Option<Uuid>,
    my_role: String,
    head_seq_id: i64,
    timeline_epoch: i32,
    last_message_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, FromRow)]
struct ConvHeaderRow {
    id: Uuid,
    conv_type: String,
    title: Option<String>,
    avatar_media_id: Option<Uuid>,
    head_seq_id: i64,
    timeline_epoch: i32,
    last_message_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, FromRow)]
struct MemberDetailRow {
    user_id: Uuid,
    username: String,
    display_name: String,
    avatar_media_id: Option<Uuid>,
    role: String,
    joined_at: DateTime<Utc>,
}

/// `PostgreSQL` 18 implementation of [`ConversationsRepository`].
#[derive(Debug, Clone)]
pub struct PgConversationsRepository {
    pool: PgPool,
}

impl PgConversationsRepository {
    /// Creates a new `PostgreSQL` conversations repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// Builds a sequenced `SYSTEM_GROUP` message + [`proto::ConversationEvent`] whose JSON metadata
/// matches `chat_sync_engine::watermark::parse_system_event` 1:1.
fn build_system_event_parts(
    spec: &SystemEventSpec<'_>,
    timeline_epoch: u32,
    seq_id: u64,
    now: DateTime<Utc>,
) -> (Uuid, String, proto::ConversationEvent, proto::MessageItem) {
    let server_msg_id = Uuid::now_v7();
    let target_str = spec
        .target_user_id
        .map_or_else(String::new, |id| id.to_string());
    let title_str = spec.new_title.unwrap_or_default().to_owned();
    let proto_role = spec
        .new_role
        .map_or(proto::MemberRole::Unspecified, MemberRoleDto::to_proto);

    let metadata_json = json!({
        "event_kind": spec.event_kind,
        "actor_user_id": spec.actor_user_id.to_string(),
        "target_user_id": target_str,
        "new_role": spec.new_role.map(MemberRoleDto::as_db_str),
        "new_title": title_str,
    })
    .to_string();

    let conv_event = proto::ConversationEvent {
        conversation_id: spec.conversation_id.to_string(),
        event_kind: spec.event_kind.to_owned(),
        actor_user_id: spec.actor_user_id.to_string(),
        target_user_id: target_str,
        new_role: proto_role as i32,
        new_title: title_str,
        timeline_epoch,
        seq_id,
    };

    let msg_item = proto::MessageItem {
        server_msg_id: server_msg_id.to_string(),
        client_msg_id: server_msg_id.to_string(),
        conversation_id: spec.conversation_id.to_string(),
        timeline_epoch,
        seq_id,
        sender_id: spec.actor_user_id.to_string(),
        msg_type: MessageKind::SystemGroup.to_proto() as i32,
        body_text: String::new(),
        media: None,
        reply_to_msg_id: String::new(),
        created_at_ms: now.timestamp_millis(),
        edited_at_ms: 0,
        revoked_at_ms: 0,
        e2ee_ciphertext: Vec::new(),
        system_event: Some(conv_event.clone()),
    };

    (server_msg_id, metadata_json, conv_event, msg_item)
}

#[derive(Debug, Clone)]
struct SystemEventSpec<'a> {
    conversation_id: Uuid,
    event_kind: &'a str,
    actor_user_id: Uuid,
    target_user_id: Option<Uuid>,
    new_role: Option<MemberRoleDto>,
    new_title: Option<&'a str>,
    notify_user_ids: Vec<Uuid>,
}

async fn pg_append_system_event(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    spec: SystemEventSpec<'_>,
    now: DateTime<Utc>,
) -> Result<EmittedSystemEvent, AppError> {
    let (head_seq_id, timeline_epoch): (i64, i32) = sqlx::query_as(
        "SELECT head_seq_id, timeline_epoch FROM conversations WHERE id = $1 FOR UPDATE",
    )
    .bind(spec.conversation_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;

    let next_seq_i64 = head_seq_id
        .checked_add(1)
        .ok_or_else(|| AppError::Internal(Box::new(std::io::Error::other("seq overflow"))))?;
    let epoch_u32 = u32::try_from(timeline_epoch).unwrap_or(1);
    let seq_u64 = u64::try_from(next_seq_i64).unwrap_or(1);

    let (server_msg_id, metadata_json, event, message) =
        build_system_event_parts(&spec, epoch_u32, seq_u64, now);

    sqlx::query(
        "UPDATE conversations \
         SET head_seq_id = $2, last_message_at = $3, updated_at = $3 \
         WHERE id = $1",
    )
    .bind(spec.conversation_id)
    .bind(next_seq_i64)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;

    sqlx::query(
        "INSERT INTO messages ( \
             conversation_id, timeline_epoch, seq_id, created_at, \
             server_msg_id, sender_id, client_msg_id, msg_type, \
             body_text, media_id, reply_to_msg_id, metadata_json \
         ) VALUES ($1, $2, $3, $4, $5, $6, $7, 'SYSTEM_GROUP', NULL, NULL, NULL, $8::JSONB)",
    )
    .bind(spec.conversation_id)
    .bind(timeline_epoch)
    .bind(next_seq_i64)
    .bind(now)
    .bind(server_msg_id)
    .bind(spec.actor_user_id)
    .bind(server_msg_id)
    .bind(metadata_json)
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok(EmittedSystemEvent {
        event,
        message,
        notify_user_ids: spec.notify_user_ids,
    })
}

async fn pg_fetch_detail_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
) -> Result<ConversationDetailDto, AppError> {
    let header = sqlx::query_as::<_, ConvHeaderRow>(
        "SELECT id, conv_type, title, avatar_media_id, head_seq_id, timeline_epoch, \
                last_message_at, created_at \
         FROM conversations \
         WHERE id = $1",
    )
    .bind(conversation_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?
    .ok_or(AppError::Forbidden)?;

    let member_rows = sqlx::query_as::<_, MemberDetailRow>(
        "SELECT cm.user_id, u.username, u.display_name, u.avatar_media_id, cm.role, cm.joined_at \
         FROM conversation_members cm \
         INNER JOIN users u ON u.id = cm.user_id \
         WHERE cm.conversation_id = $1 \
         ORDER BY cm.joined_at ASC, cm.user_id ASC",
    )
    .bind(conversation_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;

    let mut members = Vec::with_capacity(member_rows.len());
    for row in member_rows {
        members.push(MemberItemDto {
            user_id: row.user_id,
            username: row.username,
            display_name: row.display_name,
            avatar_media_id: row.avatar_media_id,
            role: MemberRoleDto::from_db_str(&row.role)?,
            joined_at: row.joined_at,
        });
    }

    Ok(ConversationDetailDto {
        id: header.id,
        conv_type: ConversationTypeDto::from_db_str(&header.conv_type)?,
        title: header.title,
        avatar_media_id: header.avatar_media_id,
        head_seq_id: header.head_seq_id,
        timeline_epoch: header.timeline_epoch,
        last_message_at: header.last_message_at,
        created_at: header.created_at,
        members,
    })
}

async fn pg_lock_group_and_caller_role(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
    caller_id: Uuid,
) -> Result<MemberRoleDto, AppError> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT c.conv_type, cm.role \
         FROM conversation_members cm \
         INNER JOIN conversations c ON c.id = cm.conversation_id \
         WHERE cm.conversation_id = $1 AND cm.user_id = $2 \
         FOR UPDATE OF c",
    )
    .bind(conversation_id)
    .bind(caller_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;

    let Some((conv_type, role_str)) = row else {
        return Err(AppError::Forbidden);
    };
    if conv_type != ConversationTypeDto::Group.as_db_str() {
        return Err(AppError::Forbidden);
    }
    MemberRoleDto::from_db_str(&role_str)
}

#[async_trait]
impl ConversationsRepository for PgConversationsRepository {
    async fn list_for_user(
        &self,
        user_id: Uuid,
        cursor: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<(Vec<ConversationSummaryDto>, Option<DateTime<Utc>>), AppError> {
        let rows = sqlx::query_as::<_, ConvSummaryRow>(
            "SELECT c.id, c.conv_type, c.title, c.avatar_media_id, cm.role AS my_role, \
                    c.head_seq_id, c.timeline_epoch, c.last_message_at, c.created_at \
             FROM conversation_members cm \
             INNER JOIN conversations c ON c.id = cm.conversation_id \
             WHERE cm.user_id = $1 \
               AND ($2::TIMESTAMPTZ IS NULL OR COALESCE(c.last_message_at, c.created_at) < $2) \
             ORDER BY COALESCE(c.last_message_at, c.created_at) DESC, c.id DESC \
             LIMIT $3",
        )
        .bind(user_id)
        .bind(cursor)
        .bind(limit.saturating_add(1))
        .fetch_all(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let limit_usize = usize::try_from(limit).unwrap_or(50);
        let has_more = rows.len() > limit_usize;
        let mut conversations = Vec::with_capacity(limit_usize.min(rows.len()));
        for row in rows.into_iter().take(limit_usize) {
            conversations.push(ConversationSummaryDto {
                id: row.id,
                conv_type: ConversationTypeDto::from_db_str(&row.conv_type)?,
                title: row.title,
                avatar_media_id: row.avatar_media_id,
                my_role: MemberRoleDto::from_db_str(&row.my_role)?,
                head_seq_id: row.head_seq_id,
                timeline_epoch: row.timeline_epoch,
                last_message_at: row.last_message_at,
                created_at: row.created_at,
            });
        }
        let next_cursor = if has_more {
            conversations
                .last()
                .map(|c| c.last_message_at.unwrap_or(c.created_at))
        } else {
            None
        };
        Ok((conversations, next_cursor))
    }

    async fn create_direct(
        &self,
        creator_id: Uuid,
        peer_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError> {
        if is_blocked_between_pg(&self.pool, creator_id, peer_id).await? {
            return Err(AppError::Forbidden);
        }

        let peer_active: Option<(i32,)> =
            sqlx::query_as("SELECT 1 FROM users WHERE id = $1 AND status <> 'DELETED'")
                .bind(peer_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
        if peer_active.is_none() {
            return Err(AppError::NotFound);
        }

        let pair_key = canonical_direct_pair_key(creator_id, peer_id);
        let new_id = Uuid::now_v7();
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let inserted = sqlx::query(
            "INSERT INTO conversations (id, conv_type, direct_pair_key, created_by, created_at, updated_at) \
             VALUES ($1, 'DIRECT', $2, $3, $4, $4) \
             ON CONFLICT (direct_pair_key) WHERE conv_type = 'DIRECT' DO NOTHING",
        )
        .bind(new_id)
        .bind(&pair_key)
        .bind(creator_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
        let created = inserted.rows_affected() > 0;

        let conv = sqlx::query_as::<_, ConvHeaderRow>(
            "SELECT id, conv_type, title, avatar_media_id, head_seq_id, timeline_epoch, \
                    last_message_at, created_at \
             FROM conversations \
             WHERE direct_pair_key = $1",
        )
        .bind(&pair_key)
        .fetch_one(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        for uid in [creator_id, peer_id] {
            sqlx::query(
                "INSERT INTO conversation_members (conversation_id, user_id, role, joined_at) \
                 VALUES ($1, $2, 'MEMBER', $3) \
                 ON CONFLICT (conversation_id, user_id) DO NOTHING",
            )
            .bind(conv.id)
            .bind(uid)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        }

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(CreateConversationOutcome {
            conversation: ConversationSummaryDto {
                id: conv.id,
                conv_type: ConversationTypeDto::Direct,
                title: conv.title,
                avatar_media_id: conv.avatar_media_id,
                my_role: MemberRoleDto::Member,
                head_seq_id: conv.head_seq_id,
                timeline_epoch: conv.timeline_epoch,
                last_message_at: conv.last_message_at,
                created_at: conv.created_at,
            },
            created,
            events: Vec::new(),
        })
    }

    async fn create_group(
        &self,
        creator_id: Uuid,
        title: &str,
        other_member_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError> {
        let conv_id = Uuid::now_v7();
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        sqlx::query(
            "INSERT INTO conversations (id, conv_type, title, created_by, created_at, updated_at) \
             VALUES ($1, 'GROUP', $2, $3, $4, $4)",
        )
        .bind(conv_id)
        .bind(title)
        .bind(creator_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        sqlx::query(
            "INSERT INTO conversation_members (conversation_id, user_id, role, joined_at) \
             VALUES ($1, $2, 'OWNER', $3)",
        )
        .bind(conv_id)
        .bind(creator_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        for member_id in other_member_ids {
            sqlx::query(
                "INSERT INTO conversation_members (conversation_id, user_id, role, joined_at) \
                 VALUES ($1, $2, 'MEMBER', $3) \
                 ON CONFLICT (conversation_id, user_id) DO NOTHING",
            )
            .bind(conv_id)
            .bind(member_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        }

        let mut notify_users = Vec::with_capacity(other_member_ids.len().saturating_add(1));
        notify_users.push(creator_id);
        notify_users.extend_from_slice(other_member_ids);

        let created_ev = pg_append_system_event(
            &mut tx,
            SystemEventSpec {
                conversation_id: conv_id,
                event_kind: "CREATED",
                actor_user_id: creator_id,
                target_user_id: None,
                new_role: Some(MemberRoleDto::Owner),
                new_title: Some(title),
                notify_user_ids: notify_users,
            },
            now,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(CreateConversationOutcome {
            conversation: ConversationSummaryDto {
                id: conv_id,
                conv_type: ConversationTypeDto::Group,
                title: Some(title.to_owned()),
                avatar_media_id: None,
                my_role: MemberRoleDto::Owner,
                head_seq_id: i64::try_from(created_ev.event.seq_id).unwrap_or(1),
                timeline_epoch: i32::try_from(created_ev.event.timeline_epoch).unwrap_or(1),
                last_message_at: Some(now),
                created_at: now,
            },
            created: true,
            events: vec![created_ev],
        })
    }

    async fn get_detail(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<ConversationDetailDto, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let is_member: Option<(i32,)> = sqlx::query_as(
            "SELECT 1 FROM conversation_members WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation_id)
        .bind(caller_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
        if is_member.is_none() {
            return Err(AppError::Forbidden);
        }

        let detail = pg_fetch_detail_in_tx(&mut tx, conversation_id).await?;
        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(detail)
    }

    async fn update_group(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        title: Option<&str>,
        avatar_media_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let role = pg_lock_group_and_caller_role(&mut tx, conversation_id, caller_id).await?;
        if !matches!(role, MemberRoleDto::Owner | MemberRoleDto::Admin) {
            return Err(AppError::Forbidden);
        }

        sqlx::query(
            "UPDATE conversations \
             SET title = COALESCE($2, title), \
                 avatar_media_id = COALESCE($3, avatar_media_id), \
                 updated_at = $4 \
             WHERE id = $1",
        )
        .bind(conversation_id)
        .bind(title)
        .bind(avatar_media_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let updated_ev = pg_append_system_event(
            &mut tx,
            SystemEventSpec {
                conversation_id,
                event_kind: "UPDATED",
                actor_user_id: caller_id,
                target_user_id: None,
                new_role: None,
                new_title: title,
                notify_user_ids: Vec::new(),
            },
            now,
        )
        .await?;

        let detail = pg_fetch_detail_in_tx(&mut tx, conversation_id).await?;
        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(MutateConversationOutcome {
            detail,
            events: vec![updated_ev],
        })
    }

    async fn add_members(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        user_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let role = pg_lock_group_and_caller_role(&mut tx, conversation_id, caller_id).await?;
        if !matches!(role, MemberRoleDto::Owner | MemberRoleDto::Admin) {
            return Err(AppError::Forbidden);
        }

        let (current_count,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM conversation_members WHERE conversation_id = $1")
                .bind(conversation_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
        let current_usize = usize::try_from(current_count).unwrap_or(0);
        if current_usize.saturating_add(user_ids.len()) > MAX_GROUP_MEMBERS {
            return Err(AppError::Conflict {
                message: format!("Group exceeds maximum {MAX_GROUP_MEMBERS} members"),
            });
        }

        let mut events = Vec::new();
        for &uid in user_ids {
            let inserted = sqlx::query(
                "INSERT INTO conversation_members (conversation_id, user_id, role, joined_at) \
                 VALUES ($1, $2, 'MEMBER', $3) \
                 ON CONFLICT (conversation_id, user_id) DO NOTHING",
            )
            .bind(conversation_id)
            .bind(uid)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

            if inserted.rows_affected() > 0 {
                let ev = pg_append_system_event(
                    &mut tx,
                    SystemEventSpec {
                        conversation_id,
                        event_kind: "MEMBER_ADDED",
                        actor_user_id: caller_id,
                        target_user_id: Some(uid),
                        new_role: Some(MemberRoleDto::Member),
                        new_title: None,
                        notify_user_ids: vec![uid],
                    },
                    now,
                )
                .await?;
                events.push(ev);
            }
        }

        let detail = pg_fetch_detail_in_tx(&mut tx, conversation_id).await?;
        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(MutateConversationOutcome { detail, events })
    }

    async fn update_member_role(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        new_role: MemberRoleDto,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let caller_role =
            pg_lock_group_and_caller_role(&mut tx, conversation_id, caller_id).await?;
        if caller_role != MemberRoleDto::Owner {
            return Err(AppError::Forbidden);
        }
        if target_user_id == caller_id {
            return Err(AppError::Conflict {
                message: "Owner must transfer ownership to another member before changing own role"
                    .to_owned(),
            });
        }

        let target_exists: Option<(String,)> = sqlx::query_as(
            "SELECT role FROM conversation_members WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation_id)
        .bind(target_user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
        if target_exists.is_none() {
            return Err(AppError::NotFound);
        }

        if new_role == MemberRoleDto::Owner {
            // Atomic OWNER transfer: demote previous OWNER to ADMIN in the same transaction.
            sqlx::query(
                "UPDATE conversation_members SET role = 'ADMIN' \
                 WHERE conversation_id = $1 AND user_id = $2",
            )
            .bind(conversation_id)
            .bind(caller_id)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        }

        sqlx::query(
            "UPDATE conversation_members SET role = $3 \
             WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation_id)
        .bind(target_user_id)
        .bind(new_role.as_db_str())
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let ev = pg_append_system_event(
            &mut tx,
            SystemEventSpec {
                conversation_id,
                event_kind: "ROLE_CHANGED",
                actor_user_id: caller_id,
                target_user_id: Some(target_user_id),
                new_role: Some(new_role),
                new_title: None,
                notify_user_ids: vec![target_user_id],
            },
            now,
        )
        .await?;

        let detail = pg_fetch_detail_in_tx(&mut tx, conversation_id).await?;
        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(MutateConversationOutcome {
            detail,
            events: vec![ev],
        })
    }

    async fn remove_member(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        successor_user_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<Vec<EmittedSystemEvent>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let caller_role =
            pg_lock_group_and_caller_role(&mut tx, conversation_id, caller_id).await?;
        let mut events = Vec::new();

        if caller_id == target_user_id {
            if caller_role == MemberRoleDto::Owner
                && let Some(ev) = pg_promote_successor_if_needed(
                    &mut tx,
                    conversation_id,
                    caller_id,
                    successor_user_id,
                    now,
                )
                .await?
            {
                events.push(ev);
            }
        } else {
            let target_role_str: Option<(String,)> = sqlx::query_as(
                "SELECT role FROM conversation_members WHERE conversation_id = $1 AND user_id = $2",
            )
            .bind(conversation_id)
            .bind(target_user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
            let Some((raw_target_role,)) = target_role_str else {
                return Err(AppError::NotFound);
            };
            let target_role = MemberRoleDto::from_db_str(&raw_target_role)?;
            validate_kick_permission(caller_role, target_role)?;
        }

        sqlx::query("DELETE FROM conversation_members WHERE conversation_id = $1 AND user_id = $2")
            .bind(conversation_id)
            .bind(target_user_id)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        events.push(
            pg_append_system_event(
                &mut tx,
                SystemEventSpec {
                    conversation_id,
                    event_kind: "MEMBER_REMOVED",
                    actor_user_id: caller_id,
                    target_user_id: Some(target_user_id),
                    new_role: None,
                    new_title: None,
                    notify_user_ids: vec![target_user_id],
                },
                now,
            )
            .await?,
        );

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(events)
    }
}

async fn pg_promote_successor_if_needed(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
    caller_id: Uuid,
    successor_user_id: Option<Uuid>,
    now: DateTime<Utc>,
) -> Result<Option<EmittedSystemEvent>, AppError> {
    let (other_count,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM conversation_members \
         WHERE conversation_id = $1 AND user_id <> $2",
    )
    .bind(conversation_id)
    .bind(caller_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;

    if other_count == 0 {
        return Ok(None);
    }
    let succ_id = successor_user_id.ok_or_else(|| AppError::Conflict {
        message: "OWNER must specify successor_user_id before leaving a non-empty group".to_owned(),
    })?;
    if succ_id == caller_id {
        return Err(AppError::InvalidInput {
            message: "successor_user_id must be another member".to_owned(),
        });
    }
    let promoted = sqlx::query(
        "UPDATE conversation_members SET role = 'OWNER' \
         WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(conversation_id)
    .bind(succ_id)
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Storage(Box::new(err)))?;
    if promoted.rows_affected() == 0 {
        return Err(AppError::InvalidInput {
            message: "successor_user_id is not a member of this group".to_owned(),
        });
    }
    let ev = pg_append_system_event(
        tx,
        SystemEventSpec {
            conversation_id,
            event_kind: "ROLE_CHANGED",
            actor_user_id: caller_id,
            target_user_id: Some(succ_id),
            new_role: Some(MemberRoleDto::Owner),
            new_title: None,
            notify_user_ids: vec![succ_id],
        },
        now,
    )
    .await?;
    Ok(Some(ev))
}

fn validate_kick_permission(
    caller_role: MemberRoleDto,
    target_role: MemberRoleDto,
) -> Result<(), AppError> {
    match (caller_role, target_role) {
        (MemberRoleDto::Owner, MemberRoleDto::Admin | MemberRoleDto::Member)
        | (MemberRoleDto::Admin, MemberRoleDto::Member) => Ok(()),
        _ => Err(AppError::Forbidden),
    }
}

#[derive(Debug, Clone)]
struct InMemoryUser {
    username: String,
    display_name: String,
    avatar_media_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
struct InMemoryMember {
    role: MemberRoleDto,
    joined_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
struct InMemoryConversation {
    id: Uuid,
    conv_type: ConversationTypeDto,
    title: Option<String>,
    avatar_media_id: Option<Uuid>,
    head_seq_id: i64,
    timeline_epoch: i32,
    last_message_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    members: HashMap<Uuid, InMemoryMember>,
    system_messages: Vec<proto::MessageItem>,
}

#[derive(Debug, Default)]
struct InMemoryConversationsInner {
    users: HashMap<Uuid, InMemoryUser>,
    conversations: HashMap<Uuid, InMemoryConversation>,
    direct_by_pair: HashMap<String, Uuid>,
    blocked_pairs: HashSet<(Uuid, Uuid)>,
}

/// Deterministic in-memory implementation of [`ConversationsRepository`] for unit tests.
#[derive(Debug)]
pub struct InMemoryConversationsRepository {
    inner: Mutex<InMemoryConversationsInner>,
    external_block_checker: Option<Arc<dyn UserBlockChecker>>,
}

impl Default for InMemoryConversationsRepository {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryConversationsRepository {
    /// Creates an empty in-memory conversations repository.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(InMemoryConversationsInner::default()),
            external_block_checker: None,
        }
    }

    /// Creates an in-memory conversations repository wired to a shared [`UserBlockChecker`].
    #[must_use]
    pub fn with_block_checker(block_checker: Arc<dyn UserBlockChecker>) -> Self {
        Self {
            inner: Mutex::new(InMemoryConversationsInner::default()),
            external_block_checker: Some(block_checker),
        }
    }

    /// Registers a test user in memory.
    pub async fn register_user(&self, id: Uuid, username: &str, display_name: &str) {
        let mut guard = self.inner.lock().await;
        guard.users.insert(
            id,
            InMemoryUser {
                username: username.to_owned(),
                display_name: display_name.to_owned(),
                avatar_media_id: None,
            },
        );
    }

    /// Adds a directional block `(blocker_id -> target_user_id)` for tests without an external checker.
    pub async fn add_block(&self, blocker_id: Uuid, target_user_id: Uuid) {
        let mut guard = self.inner.lock().await;
        guard.blocked_pairs.insert((blocker_id, target_user_id));
    }

    /// Returns recorded `SYSTEM_GROUP` messages for `conversation_id`.
    pub async fn system_messages(&self, conversation_id: Uuid) -> Vec<proto::MessageItem> {
        let guard = self.inner.lock().await;
        guard
            .conversations
            .get(&conversation_id)
            .map(|c| c.system_messages.clone())
            .unwrap_or_default()
    }
}

fn build_in_memory_detail(
    conv: &InMemoryConversation,
    users: &HashMap<Uuid, InMemoryUser>,
) -> ConversationDetailDto {
    let mut members: Vec<MemberItemDto> = conv
        .members
        .iter()
        .map(|(uid, m)| {
            let (username, display_name, avatar_media_id) = users.get(uid).map_or_else(
                || (uid.to_string(), "User".to_owned(), None),
                |u| {
                    (
                        u.username.clone(),
                        u.display_name.clone(),
                        u.avatar_media_id,
                    )
                },
            );
            MemberItemDto {
                user_id: *uid,
                username,
                display_name,
                avatar_media_id,
                role: m.role,
                joined_at: m.joined_at,
            }
        })
        .collect();
    members.sort_by(|a, b| {
        a.joined_at
            .cmp(&b.joined_at)
            .then_with(|| a.user_id.cmp(&b.user_id))
    });

    ConversationDetailDto {
        id: conv.id,
        conv_type: conv.conv_type,
        title: conv.title.clone(),
        avatar_media_id: conv.avatar_media_id,
        head_seq_id: conv.head_seq_id,
        timeline_epoch: conv.timeline_epoch,
        last_message_at: conv.last_message_at,
        created_at: conv.created_at,
        members,
    }
}

fn append_in_memory_system_event(
    conv: &mut InMemoryConversation,
    spec: SystemEventSpec<'_>,
    now: DateTime<Utc>,
) -> EmittedSystemEvent {
    conv.head_seq_id = conv.head_seq_id.saturating_add(1);
    conv.last_message_at = Some(now);
    let epoch_u32 = u32::try_from(conv.timeline_epoch).unwrap_or(1);
    let seq_u64 = u64::try_from(conv.head_seq_id).unwrap_or(1);
    let (_msg_id, _meta, event, message) = build_system_event_parts(&spec, epoch_u32, seq_u64, now);
    conv.system_messages.push(message.clone());
    EmittedSystemEvent {
        event,
        message,
        notify_user_ids: spec.notify_user_ids,
    }
}

#[async_trait]
impl ConversationsRepository for InMemoryConversationsRepository {
    async fn list_for_user(
        &self,
        user_id: Uuid,
        cursor: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<(Vec<ConversationSummaryDto>, Option<DateTime<Utc>>), AppError> {
        let guard = self.inner.lock().await;
        let mut items: Vec<ConversationSummaryDto> = guard
            .conversations
            .values()
            .filter_map(|c| {
                let member = c.members.get(&user_id)?;
                let activity = c.last_message_at.unwrap_or(c.created_at);
                if cursor.is_some_and(|cur| activity >= cur) {
                    return None;
                }
                Some(ConversationSummaryDto {
                    id: c.id,
                    conv_type: c.conv_type,
                    title: c.title.clone(),
                    avatar_media_id: c.avatar_media_id,
                    my_role: member.role,
                    head_seq_id: c.head_seq_id,
                    timeline_epoch: c.timeline_epoch,
                    last_message_at: c.last_message_at,
                    created_at: c.created_at,
                })
            })
            .collect();

        items.sort_by(|a, b| {
            let a_ts = a.last_message_at.unwrap_or(a.created_at);
            let b_ts = b.last_message_at.unwrap_or(b.created_at);
            b_ts.cmp(&a_ts).then_with(|| b.id.cmp(&a.id))
        });

        let limit_usize = usize::try_from(limit).unwrap_or(50);
        let has_more = items.len() > limit_usize;
        items.truncate(limit_usize);
        let next_cursor = if has_more {
            items
                .last()
                .map(|c| c.last_message_at.unwrap_or(c.created_at))
        } else {
            None
        };
        Ok((items, next_cursor))
    }

    async fn create_direct(
        &self,
        creator_id: Uuid,
        peer_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError> {
        if let Some(ref checker) = self.external_block_checker {
            checker
                .ensure_not_blocked_either_way(creator_id, peer_id)
                .await?;
        }
        let mut guard = self.inner.lock().await;
        if guard.blocked_pairs.contains(&(creator_id, peer_id))
            || guard.blocked_pairs.contains(&(peer_id, creator_id))
        {
            return Err(AppError::Forbidden);
        }
        if !guard.users.contains_key(&peer_id) {
            return Err(AppError::NotFound);
        }

        let pair_key = canonical_direct_pair_key(creator_id, peer_id);
        if let Some(&existing_id) = guard.direct_by_pair.get(&pair_key)
            && let Some(conv) = guard.conversations.get(&existing_id)
        {
            return Ok(CreateConversationOutcome {
                conversation: ConversationSummaryDto {
                    id: conv.id,
                    conv_type: ConversationTypeDto::Direct,
                    title: conv.title.clone(),
                    avatar_media_id: conv.avatar_media_id,
                    my_role: MemberRoleDto::Member,
                    head_seq_id: conv.head_seq_id,
                    timeline_epoch: conv.timeline_epoch,
                    last_message_at: conv.last_message_at,
                    created_at: conv.created_at,
                },
                created: false,
                events: Vec::new(),
            });
        }

        let conv_id = Uuid::now_v7();
        let mut members = HashMap::new();
        members.insert(
            creator_id,
            InMemoryMember {
                role: MemberRoleDto::Member,
                joined_at: now,
            },
        );
        members.insert(
            peer_id,
            InMemoryMember {
                role: MemberRoleDto::Member,
                joined_at: now,
            },
        );
        guard.direct_by_pair.insert(pair_key, conv_id);
        guard.conversations.insert(
            conv_id,
            InMemoryConversation {
                id: conv_id,
                conv_type: ConversationTypeDto::Direct,
                title: None,
                avatar_media_id: None,
                head_seq_id: 0,
                timeline_epoch: 1,
                last_message_at: None,
                created_at: now,
                members,
                system_messages: Vec::new(),
            },
        );

        Ok(CreateConversationOutcome {
            conversation: ConversationSummaryDto {
                id: conv_id,
                conv_type: ConversationTypeDto::Direct,
                title: None,
                avatar_media_id: None,
                my_role: MemberRoleDto::Member,
                head_seq_id: 0,
                timeline_epoch: 1,
                last_message_at: None,
                created_at: now,
            },
            created: true,
            events: Vec::new(),
        })
    }

    async fn create_group(
        &self,
        creator_id: Uuid,
        title: &str,
        other_member_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError> {
        let mut guard = self.inner.lock().await;
        let conv_id = Uuid::now_v7();
        let mut members = HashMap::new();
        members.insert(
            creator_id,
            InMemoryMember {
                role: MemberRoleDto::Owner,
                joined_at: now,
            },
        );
        for &uid in other_member_ids {
            members.entry(uid).or_insert(InMemoryMember {
                role: MemberRoleDto::Member,
                joined_at: now,
            });
        }
        let mut conv = InMemoryConversation {
            id: conv_id,
            conv_type: ConversationTypeDto::Group,
            title: Some(title.to_owned()),
            avatar_media_id: None,
            head_seq_id: 0,
            timeline_epoch: 1,
            last_message_at: None,
            created_at: now,
            members,
            system_messages: Vec::new(),
        };
        let mut notify_users = Vec::with_capacity(other_member_ids.len().saturating_add(1));
        notify_users.push(creator_id);
        notify_users.extend_from_slice(other_member_ids);
        let ev = append_in_memory_system_event(
            &mut conv,
            SystemEventSpec {
                conversation_id: conv_id,
                event_kind: "CREATED",
                actor_user_id: creator_id,
                target_user_id: None,
                new_role: Some(MemberRoleDto::Owner),
                new_title: Some(title),
                notify_user_ids: notify_users,
            },
            now,
        );
        let summary = ConversationSummaryDto {
            id: conv.id,
            conv_type: conv.conv_type,
            title: conv.title.clone(),
            avatar_media_id: conv.avatar_media_id,
            my_role: MemberRoleDto::Owner,
            head_seq_id: conv.head_seq_id,
            timeline_epoch: conv.timeline_epoch,
            last_message_at: conv.last_message_at,
            created_at: conv.created_at,
        };
        guard.conversations.insert(conv_id, conv);
        Ok(CreateConversationOutcome {
            conversation: summary,
            created: true,
            events: vec![ev],
        })
    }

    async fn get_detail(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<ConversationDetailDto, AppError> {
        let guard = self.inner.lock().await;
        let conv = guard
            .conversations
            .get(&conversation_id)
            .ok_or(AppError::Forbidden)?;
        if !conv.members.contains_key(&caller_id) {
            return Err(AppError::Forbidden);
        }
        Ok(build_in_memory_detail(conv, &guard.users))
    }

    async fn update_group(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        title: Option<&str>,
        avatar_media_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        let mut guard = self.inner.lock().await;
        let users_snapshot = guard.users.clone();
        let conv = guard
            .conversations
            .get_mut(&conversation_id)
            .ok_or(AppError::Forbidden)?;
        if conv.conv_type != ConversationTypeDto::Group {
            return Err(AppError::Forbidden);
        }
        let caller_role = conv
            .members
            .get(&caller_id)
            .map(|m| m.role)
            .ok_or(AppError::Forbidden)?;
        if !matches!(caller_role, MemberRoleDto::Owner | MemberRoleDto::Admin) {
            return Err(AppError::Forbidden);
        }
        if let Some(t) = title {
            conv.title = Some(t.to_owned());
        }
        if let Some(av) = avatar_media_id {
            conv.avatar_media_id = Some(av);
        }
        let ev = append_in_memory_system_event(
            conv,
            SystemEventSpec {
                conversation_id,
                event_kind: "UPDATED",
                actor_user_id: caller_id,
                target_user_id: None,
                new_role: None,
                new_title: title,
                notify_user_ids: Vec::new(),
            },
            now,
        );
        let detail = build_in_memory_detail(conv, &users_snapshot);
        Ok(MutateConversationOutcome {
            detail,
            events: vec![ev],
        })
    }

    async fn add_members(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        user_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        let mut guard = self.inner.lock().await;
        let users_snapshot = guard.users.clone();
        let conv = guard
            .conversations
            .get_mut(&conversation_id)
            .ok_or(AppError::Forbidden)?;
        if conv.conv_type != ConversationTypeDto::Group {
            return Err(AppError::Forbidden);
        }
        let caller_role = conv
            .members
            .get(&caller_id)
            .map(|m| m.role)
            .ok_or(AppError::Forbidden)?;
        if !matches!(caller_role, MemberRoleDto::Owner | MemberRoleDto::Admin) {
            return Err(AppError::Forbidden);
        }
        if conv.members.len().saturating_add(user_ids.len()) > MAX_GROUP_MEMBERS {
            return Err(AppError::Conflict {
                message: format!("Group exceeds maximum {MAX_GROUP_MEMBERS} members"),
            });
        }
        let mut events = Vec::new();
        for &uid in user_ids {
            if let std::collections::hash_map::Entry::Vacant(slot) = conv.members.entry(uid) {
                slot.insert(InMemoryMember {
                    role: MemberRoleDto::Member,
                    joined_at: now,
                });
                events.push(append_in_memory_system_event(
                    conv,
                    SystemEventSpec {
                        conversation_id,
                        event_kind: "MEMBER_ADDED",
                        actor_user_id: caller_id,
                        target_user_id: Some(uid),
                        new_role: Some(MemberRoleDto::Member),
                        new_title: None,
                        notify_user_ids: vec![uid],
                    },
                    now,
                ));
            }
        }
        let detail = build_in_memory_detail(conv, &users_snapshot);
        Ok(MutateConversationOutcome { detail, events })
    }

    async fn update_member_role(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        new_role: MemberRoleDto,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        let mut guard = self.inner.lock().await;
        let users_snapshot = guard.users.clone();
        let conv = guard
            .conversations
            .get_mut(&conversation_id)
            .ok_or(AppError::Forbidden)?;
        if conv.conv_type != ConversationTypeDto::Group {
            return Err(AppError::Forbidden);
        }
        let caller_role = conv
            .members
            .get(&caller_id)
            .map(|m| m.role)
            .ok_or(AppError::Forbidden)?;
        if caller_role != MemberRoleDto::Owner {
            return Err(AppError::Forbidden);
        }
        if target_user_id == caller_id {
            return Err(AppError::Conflict {
                message: "Owner must transfer ownership before changing own role".to_owned(),
            });
        }
        if !conv.members.contains_key(&target_user_id) {
            return Err(AppError::NotFound);
        }
        if new_role == MemberRoleDto::Owner
            && let Some(prev_owner) = conv.members.get_mut(&caller_id)
        {
            prev_owner.role = MemberRoleDto::Admin;
        }
        if let Some(target) = conv.members.get_mut(&target_user_id) {
            target.role = new_role;
        }
        let ev = append_in_memory_system_event(
            conv,
            SystemEventSpec {
                conversation_id,
                event_kind: "ROLE_CHANGED",
                actor_user_id: caller_id,
                target_user_id: Some(target_user_id),
                new_role: Some(new_role),
                new_title: None,
                notify_user_ids: vec![target_user_id],
            },
            now,
        );
        let detail = build_in_memory_detail(conv, &users_snapshot);
        Ok(MutateConversationOutcome {
            detail,
            events: vec![ev],
        })
    }

    async fn remove_member(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        successor_user_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<Vec<EmittedSystemEvent>, AppError> {
        let mut guard = self.inner.lock().await;
        let conv = guard
            .conversations
            .get_mut(&conversation_id)
            .ok_or(AppError::Forbidden)?;
        if conv.conv_type != ConversationTypeDto::Group {
            return Err(AppError::Forbidden);
        }
        let caller_role = conv
            .members
            .get(&caller_id)
            .map(|m| m.role)
            .ok_or(AppError::Forbidden)?;
        let mut events = Vec::new();

        if caller_id == target_user_id {
            if caller_role == MemberRoleDto::Owner && conv.members.len() > 1 {
                let succ_id = successor_user_id.ok_or_else(|| AppError::Conflict {
                    message:
                        "OWNER must specify successor_user_id before leaving a non-empty group"
                            .to_owned(),
                })?;
                if succ_id == caller_id {
                    return Err(AppError::InvalidInput {
                        message: "successor_user_id must be another member".to_owned(),
                    });
                }
                let Some(succ_member) = conv.members.get_mut(&succ_id) else {
                    return Err(AppError::InvalidInput {
                        message: "successor_user_id is not a member of this group".to_owned(),
                    });
                };
                succ_member.role = MemberRoleDto::Owner;
                events.push(append_in_memory_system_event(
                    conv,
                    SystemEventSpec {
                        conversation_id,
                        event_kind: "ROLE_CHANGED",
                        actor_user_id: caller_id,
                        target_user_id: Some(succ_id),
                        new_role: Some(MemberRoleDto::Owner),
                        new_title: None,
                        notify_user_ids: vec![succ_id],
                    },
                    now,
                ));
            }
        } else {
            let target_role = conv
                .members
                .get(&target_user_id)
                .map(|m| m.role)
                .ok_or(AppError::NotFound)?;
            validate_kick_permission(caller_role, target_role)?;
        }

        conv.members.remove(&target_user_id);
        events.push(append_in_memory_system_event(
            conv,
            SystemEventSpec {
                conversation_id,
                event_kind: "MEMBER_REMOVED",
                actor_user_id: caller_id,
                target_user_id: Some(target_user_id),
                new_role: None,
                new_title: None,
                notify_user_ids: vec![target_user_id],
            },
            now,
        ));
        Ok(events)
    }
}

/// Shared state for `/api/v1/conversations*` routes ready for `WP-09` wiring.
#[derive(Debug, Clone)]
pub struct ConversationsState {
    pub repo: Arc<dyn ConversationsRepository>,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub clock: Arc<dyn Clock>,
}

impl ConversationsState {
    /// Creates production [`ConversationsState`] backed by `PostgreSQL`.
    #[must_use]
    pub fn from_pg(
        pool: PgPool,
        rate_limiter: Arc<RateLimitState>,
        broker: Arc<dyn MessageBroker>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repo: Arc::new(PgConversationsRepository::new(pool)),
            rate_limiter,
            broker,
            clock,
        }
    }
}

async fn publish_system_events(
    broker: &dyn MessageBroker,
    conversation_id: Uuid,
    events: &[EmittedSystemEvent],
) {
    for emitted in events {
        if let Err(err) = broker
            .publish(
                BrokerTopic::Conversation(conversation_id),
                BrokerEvent::ConversationUpdated(emitted.event.clone()),
            )
            .await
        {
            warn!(
                service = "gateway",
                conversation_id = %conversation_id,
                error_code = err.error_code().as_str(),
                "failed to publish ConversationUpdated event"
            );
        }
        if let Err(err) = broker
            .publish(
                BrokerTopic::Conversation(conversation_id),
                BrokerEvent::MessageDelivered(Box::new(emitted.message.clone())),
            )
            .await
        {
            warn!(
                service = "gateway",
                conversation_id = %conversation_id,
                error_code = err.error_code().as_str(),
                "failed to publish SYSTEM_GROUP MessageDelivered event"
            );
        }
        for &uid in &emitted.notify_user_ids {
            if let Err(err) = broker
                .publish(
                    BrokerTopic::User(uid),
                    BrokerEvent::ConversationUpdated(emitted.event.clone()),
                )
                .await
            {
                warn!(
                    service = "gateway",
                    conversation_id = %conversation_id,
                    error_code = err.error_code().as_str(),
                    "failed to publish user-scoped ConversationUpdated event"
                );
            }
        }
    }
}

fn validate_group_title(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim().to_owned();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_GROUP_TITLE_CHARS {
        return Err(AppError::InvalidInput {
            message: format!("title must be 1..={MAX_GROUP_TITLE_CHARS} characters"),
        });
    }
    Ok(trimmed)
}

fn dedup_non_nil_uuids(ids: &[Uuid], exclude: Option<Uuid>) -> Result<Vec<Uuid>, AppError> {
    let mut seen = HashSet::with_capacity(ids.len());
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if id.is_nil() {
            return Err(AppError::InvalidInput {
                message: "user_ids must not contain nil UUID".to_owned(),
            });
        }
        if Some(id) == exclude {
            continue;
        }
        if seen.insert(id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// `GET /api/v1/conversations?cursor=<ts>&limit=50`
pub async fn list_conversations(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Query(query): Query<ListConversationsQuery>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let limit = i64::from(query.limit.unwrap_or(50).clamp(1, 100));
    let (conversations, next_cursor) = state
        .repo
        .list_for_user(principal.user_id, query.cursor, limit)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((
        StatusCode::OK,
        Json(ListConversationsResponse {
            conversations,
            next_cursor,
        }),
    ))
}

/// `POST /api/v1/conversations`
pub async fn create_conversation(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Json(body): Json<CreateConversationRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let others = dedup_non_nil_uuids(&body.member_user_ids, Some(principal.user_id))
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let now = state.clock.now_utc();

    let outcome = match body.conv_type {
        ConversationTypeDto::Direct => {
            if others.len() != 1 {
                return Err(HttpError::with_request_id(
                    AppError::InvalidInput {
                        message: "DIRECT conversation requires exactly one distinct peer user_id"
                            .to_owned(),
                    },
                    req_id.0,
                ));
            }
            let Some(&peer_id) = others.first() else {
                return Err(HttpError::with_request_id(
                    AppError::InvalidInput {
                        message: "missing peer user_id".to_owned(),
                    },
                    req_id.0,
                ));
            };
            state
                .repo
                .create_direct(principal.user_id, peer_id, now)
                .await
                .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        }
        ConversationTypeDto::Group => {
            let raw_title = body.title.as_deref().ok_or_else(|| {
                HttpError::with_request_id(
                    AppError::InvalidInput {
                        message: "GROUP conversation requires a non-empty title".to_owned(),
                    },
                    req_id.0.clone(),
                )
            })?;
            let title = validate_group_title(raw_title)
                .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
            if others.len().saturating_add(1) > MAX_GROUP_MEMBERS {
                return Err(HttpError::with_request_id(
                    AppError::InvalidInput {
                        message: format!("Group exceeds maximum {MAX_GROUP_MEMBERS} members"),
                    },
                    req_id.0,
                ));
            }
            state
                .repo
                .create_group(principal.user_id, &title, &others, now)
                .await
                .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        }
    };

    publish_system_events(
        state.broker.as_ref(),
        outcome.conversation.id,
        &outcome.events,
    )
    .await;

    let status = if outcome.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(outcome.conversation)))
}

/// `GET /api/v1/conversations/{conversation_id}`
pub async fn get_conversation(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(conversation_id): Path<Uuid>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let detail = state
        .repo
        .get_detail(principal.user_id, conversation_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((StatusCode::OK, Json(detail)))
}

/// `PATCH /api/v1/conversations/{conversation_id}`
pub async fn update_conversation(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(conversation_id): Path<Uuid>,
    Json(body): Json<UpdateConversationRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let cleaned_title = match body.title.as_deref() {
        Some(raw) => Some(
            validate_group_title(raw)
                .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?,
        ),
        None => None,
    };
    if cleaned_title.is_none() && body.avatar_media_id.is_none() {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: "At least one of title or avatar_media_id must be provided".to_owned(),
            },
            req_id.0,
        ));
    }

    let outcome = state
        .repo
        .update_group(
            principal.user_id,
            conversation_id,
            cleaned_title.as_deref(),
            body.avatar_media_id,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    publish_system_events(state.broker.as_ref(), conversation_id, &outcome.events).await;
    Ok((StatusCode::OK, Json(outcome.detail)))
}

/// `POST /api/v1/conversations/{conversation_id}/members`
pub async fn add_members(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(conversation_id): Path<Uuid>,
    Json(body): Json<AddMembersRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let unique_ids = dedup_non_nil_uuids(&body.user_ids, None)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    if unique_ids.is_empty() || unique_ids.len() > MAX_ADD_MEMBERS_BATCH {
        return Err(HttpError::with_request_id(
            AppError::InvalidInput {
                message: format!("user_ids must contain 1..={MAX_ADD_MEMBERS_BATCH} valid UUIDs"),
            },
            req_id.0,
        ));
    }

    let outcome = state
        .repo
        .add_members(
            principal.user_id,
            conversation_id,
            &unique_ids,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    publish_system_events(state.broker.as_ref(), conversation_id, &outcome.events).await;
    Ok((StatusCode::OK, Json(outcome.detail)))
}

/// `PATCH /api/v1/conversations/{conversation_id}/members/{user_id}`
pub async fn update_member_role(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path((conversation_id, target_user_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<UpdateMemberRoleRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let outcome = state
        .repo
        .update_member_role(
            principal.user_id,
            conversation_id,
            target_user_id,
            body.role,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    publish_system_events(state.broker.as_ref(), conversation_id, &outcome.events).await;
    info!(
        service = "gateway",
        request_id = %req_id.0,
        conversation_id = %conversation_id,
        new_role = body.role.as_db_str(),
        "updated group member role"
    );

    Ok((StatusCode::OK, Json(outcome.detail)))
}

/// `DELETE /api/v1/conversations/{conversation_id}/members/{user_id}?successor_user_id=<uuid>`
pub async fn remove_member(
    State(state): State<ConversationsState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path((conversation_id, target_user_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<RemoveMemberQuery>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let events = state
        .repo
        .remove_member(
            principal.user_id,
            conversation_id,
            target_user_id,
            query.successor_user_id,
            state.clock.now_utc(),
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    publish_system_events(state.broker.as_ref(), conversation_id, &events).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Mounts `/api/v1/conversations*` CRUD & RBAC member routes.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    ConversationsState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new()
        .route(
            "/api/v1/conversations",
            get(list_conversations).post(create_conversation),
        )
        .route(
            "/api/v1/conversations/{conversation_id}",
            get(get_conversation).patch(update_conversation),
        )
        .route(
            "/api/v1/conversations/{conversation_id}/members",
            post(add_members),
        )
        .route(
            "/api/v1/conversations/{conversation_id}/members/{user_id}",
            patch(update_member_role).delete(remove_member),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::body::Body;
    use axum::extract::FromRef;
    use axum::http::{Method, Request, StatusCode, header};
    use chrono::{TimeZone, Utc};
    use serde_json::{Value, json};
    use tower::ServiceExt as _;
    use uuid::Uuid;

    use chat_common::clock::{Clock as _, FixedClock};
    use chat_common::error::ErrorCode;
    use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
    use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};

    use super::{ConversationsState, InMemoryConversationsRepository, router};
    use crate::middleware::auth_jwt::AuthJwtState;
    use crate::middleware::rate_limit::RateLimitState;
    use crate::ws::session::MokaSessionRevocationCache;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[derive(Clone)]
    struct TestState {
        conversations: ConversationsState,
        jwt: AuthJwtState,
    }

    impl FromRef<TestState> for ConversationsState {
        fn from_ref(input: &TestState) -> Self {
            input.conversations.clone()
        }
    }

    impl FromRef<TestState> for AuthJwtState {
        fn from_ref(input: &TestState) -> Self {
            input.jwt.clone()
        }
    }

    struct Harness {
        app: Router,
        jwt: AuthJwtState,
        clock: Arc<FixedClock>,
        repo: Arc<InMemoryConversationsRepository>,
        broker: Arc<InProcessBroker>,
    }

    fn build_harness() -> Result<Harness, String> {
        let start = Utc
            .with_ymd_and_hms(2026, 11, 22, 12, 0, 0)
            .single()
            .ok_or_else(|| "invalid UTC date".to_owned())?;
        let clock = Arc::new(FixedClock::new(start));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [41_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let jwt = AuthJwtState::new(
            codec,
            Arc::new(MokaSessionRevocationCache::default()),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        );
        let repo = Arc::new(InMemoryConversationsRepository::new());
        let broker = Arc::new(InProcessBroker::default());
        let conversations = ConversationsState {
            repo: Arc::clone(&repo) as Arc<_>,
            rate_limiter: Arc::new(RateLimitState::new()),
            broker: Arc::clone(&broker) as Arc<_>,
            clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        };
        let app = router().with_state(TestState {
            conversations,
            jwt: jwt.clone(),
        });
        Ok(Harness {
            app,
            jwt,
            clock,
            repo,
            broker,
        })
    }

    fn issue_token(
        jwt: &AuthJwtState,
        clock: &FixedClock,
        user_id: Uuid,
    ) -> Result<String, String> {
        jwt.jwt_codec
            .issue_access_token(
                user_id,
                Uuid::now_v7(),
                1,
                clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .map(|tok| tok.expose().clone())
            .map_err(|err| format!("issue token failed: {err}"))
    }

    async fn read_json(
        resp: axum::response::Response,
    ) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024).await?;
        let val = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)?
        };
        Ok((status, val))
    }

    #[tokio::test]
    async fn direct_conversation_deduplicates_pair_key_and_rejects_bidirectional_block_with_403()
    -> TestResult {
        // Arrange
        let harness = build_harness()?;
        let alice = Uuid::now_v7();
        let bob = Uuid::now_v7();
        let blocked = Uuid::now_v7();
        harness.repo.register_user(alice, "alice", "Alice").await;
        harness.repo.register_user(bob, "bob", "Bob").await;
        harness
            .repo
            .register_user(blocked, "blocked", "Blocked")
            .await;
        harness.repo.add_block(blocked, alice).await;

        let alice_jwt = issue_token(&harness.jwt, &harness.clock, alice)?;
        let bob_jwt = issue_token(&harness.jwt, &harness.clock, bob)?;

        // Act 1: Alice creates DIRECT with Bob -> 201 Created
        let req1 = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/conversations")
            .header(header::AUTHORIZATION, format!("Bearer {alice_jwt}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "conv_type": "DIRECT", "member_user_ids": [bob] }).to_string(),
            ))?;
        let (st1, body1) = read_json(harness.app.clone().oneshot(req1).await?).await?;

        // Act 2: Bob creates DIRECT with Alice -> 200 OK with same conversation ID
        let req2 = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/conversations")
            .header(header::AUTHORIZATION, format!("Bearer {bob_jwt}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "conv_type": "DIRECT", "member_user_ids": [alice] }).to_string(),
            ))?;
        let (st2, body2) = read_json(harness.app.clone().oneshot(req2).await?).await?;

        // Act 3: Alice tries DIRECT with user who blocked her -> 403 FORBIDDEN
        let req3 = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/conversations")
            .header(header::AUTHORIZATION, format!("Bearer {alice_jwt}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "conv_type": "DIRECT", "member_user_ids": [blocked] }).to_string(),
            ))?;
        let (st3, body3) = read_json(harness.app.oneshot(req3).await?).await?;

        // Assert
        assert_eq!(st1, StatusCode::CREATED);
        assert_eq!(st2, StatusCode::OK);
        assert_eq!(body1["id"], body2["id"]);
        assert_eq!(st3, StatusCode::FORBIDDEN);
        assert_eq!(body3["error_code"], ErrorCode::Forbidden.as_str());
        Ok(())
    }

    async fn send_json(
        app: &Router,
        method: Method,
        uri: &str,
        jwt: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {jwt}"));
        let req_body = if let Some(val) = body {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(val.to_string())
        } else {
            Body::empty()
        };
        read_json(app.clone().oneshot(builder.body(req_body)?).await?).await
    }

    async fn setup_test_group(
        harness: &Harness,
        owner: Uuid,
        member_a: Uuid,
    ) -> Result<(Uuid, String), Box<dyn std::error::Error>> {
        harness.repo.register_user(owner, "owner", "Owner").await;
        harness
            .repo
            .register_user(member_a, "member_a", "Member A")
            .await;
        let owner_jwt = issue_token(&harness.jwt, &harness.clock, owner)?;
        let (create_st, create_json) = send_json(
            &harness.app,
            Method::POST,
            "/api/v1/conversations",
            &owner_jwt,
            Some(json!({
                "conv_type": "GROUP",
                "title": "Core Team",
                "member_user_ids": [member_a]
            })),
        )
        .await?;
        assert_eq!(create_st, StatusCode::CREATED);
        let conv_id = Uuid::parse_str(
            create_json["id"]
                .as_str()
                .ok_or_else(|| "missing conversation id".to_owned())?,
        )?;
        Ok((conv_id, owner_jwt))
    }

    #[tokio::test]
    async fn group_rbac_enforces_anti_idor_and_atomic_owner_transfer_with_system_events()
    -> TestResult {
        // Arrange
        let harness = build_harness()?;
        let (owner, member_a, outsider) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        harness
            .repo
            .register_user(outsider, "outsider", "Outsider")
            .await;
        let (conv_id, owner_jwt) = setup_test_group(&harness, owner, member_a).await?;
        let member_a_jwt = issue_token(&harness.jwt, &harness.clock, member_a)?;
        let outsider_jwt = issue_token(&harness.jwt, &harness.clock, outsider)?;
        let mut conv_sub = harness
            .broker
            .subscribe(BrokerTopic::Conversation(conv_id))
            .await?;

        // Act: Anti-IDOR outsider GET -> 403; MEMBER PATCH -> 403; OWNER transfers OWNER -> member_a
        let (idor_st, _) = send_json(
            &harness.app,
            Method::GET,
            &format!("/api/v1/conversations/{conv_id}"),
            &outsider_jwt,
            None,
        )
        .await?;
        let (member_patch_st, _) = send_json(
            &harness.app,
            Method::PATCH,
            &format!("/api/v1/conversations/{conv_id}"),
            &member_a_jwt,
            Some(json!({ "title": "Hijacked" })),
        )
        .await?;
        let (transfer_st, transfer_json) = send_json(
            &harness.app,
            Method::PATCH,
            &format!("/api/v1/conversations/{conv_id}/members/{member_a}"),
            &owner_jwt,
            Some(json!({ "role": "OWNER" })),
        )
        .await?;
        let broker_msg = conv_sub
            .recv()
            .await
            .map_err(|e| format!("broker recv failed: {e:?}"))?;
        let sys_msgs = harness.repo.system_messages(conv_id).await;

        // Assert
        assert_eq!(idor_st, StatusCode::FORBIDDEN);
        assert_eq!(member_patch_st, StatusCode::FORBIDDEN);
        assert_eq!(transfer_st, StatusCode::OK);
        let members = transfer_json["members"]
            .as_array()
            .ok_or_else(|| "missing members array".to_owned())?;
        assert_eq!(
            members
                .iter()
                .find(|m| m["user_id"] == owner.to_string())
                .and_then(|m| m["role"].as_str()),
            Some("ADMIN")
        );
        assert_eq!(
            members
                .iter()
                .find(|m| m["user_id"] == member_a.to_string())
                .and_then(|m| m["role"].as_str()),
            Some("OWNER")
        );
        assert!(matches!(
            broker_msg.event,
            BrokerEvent::ConversationUpdated(_)
        ));
        assert_eq!(sys_msgs.len(), 2);
        assert!(
            sys_msgs
                .iter()
                .all(|m| m.seq_id >= 1 && m.system_event.is_some())
        );
        Ok(())
    }

    #[tokio::test]
    async fn owner_self_leave_requires_successor_when_other_members_remain() -> TestResult {
        // Arrange
        let harness = build_harness()?;
        let (owner, member_a, member_b) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        harness
            .repo
            .register_user(member_b, "member_b", "Member B")
            .await;
        let (conv_id, owner_jwt) = setup_test_group(&harness, owner, member_a).await?;
        let member_b_jwt = issue_token(&harness.jwt, &harness.clock, member_b)?;

        // Act: Add member_b; OWNER leave without successor -> 409 CONFLICT; leave with successor -> 204
        let (add_st, _) = send_json(
            &harness.app,
            Method::POST,
            &format!("/api/v1/conversations/{conv_id}/members"),
            &owner_jwt,
            Some(json!({ "user_ids": [member_b] })),
        )
        .await?;
        let (conflict_st, conflict_json) = send_json(
            &harness.app,
            Method::DELETE,
            &format!("/api/v1/conversations/{conv_id}/members/{owner}"),
            &owner_jwt,
            None,
        )
        .await?;
        let (leave_ok_st, _) = send_json(
            &harness.app,
            Method::DELETE,
            &format!(
                "/api/v1/conversations/{conv_id}/members/{owner}?successor_user_id={member_b}"
            ),
            &owner_jwt,
            None,
        )
        .await?;
        let (detail_st, detail_json) = send_json(
            &harness.app,
            Method::GET,
            &format!("/api/v1/conversations/{conv_id}"),
            &member_b_jwt,
            None,
        )
        .await?;

        // Assert
        assert_eq!(add_st, StatusCode::OK);
        assert_eq!(conflict_st, StatusCode::CONFLICT);
        assert_eq!(conflict_json["error_code"], ErrorCode::Conflict.as_str());
        assert_eq!(leave_ok_st, StatusCode::NO_CONTENT);
        assert_eq!(detail_st, StatusCode::OK);
        let members = detail_json["members"]
            .as_array()
            .ok_or_else(|| "missing members".to_owned())?;
        assert_eq!(
            members
                .iter()
                .find(|m| m["user_id"] == member_b.to_string())
                .and_then(|m| m["role"].as_str()),
            Some("OWNER")
        );
        Ok(())
    }
}

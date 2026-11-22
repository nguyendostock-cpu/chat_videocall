//! `PostgreSQL` transactional helpers for `SYSTEM_GROUP` sequencing & conversation detail fetch.

use chrono::{DateTime, Utc};
use sqlx::FromRow;
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::domain::{SystemEventSpec, build_system_event_parts};
use super::super::types::{
    ConversationDetailDto, ConversationTypeDto, EmittedSystemEvent, MemberItemDto, MemberRoleDto,
};

const SQL_LOCK_CONV_SEQ: &str = "\
SELECT head_seq_id, timeline_epoch FROM conversations WHERE id = $1 FOR UPDATE";

const SQL_ADVANCE_CONV_HEAD_SEQ: &str = "\
UPDATE conversations
SET head_seq_id = $2, last_message_at = $3, updated_at = $3
WHERE id = $1";

const SQL_INSERT_SYSTEM_GROUP_MESSAGE: &str = "\
INSERT INTO messages (
    conversation_id, timeline_epoch, seq_id, created_at,
    server_msg_id, sender_id, client_msg_id, msg_type,
    body_text, media_id, reply_to_msg_id, metadata_json
) VALUES ($1, $2, $3, $4, $5, $6, $7, 'SYSTEM_GROUP', NULL, NULL, NULL, $8::JSONB)";

const SQL_SELECT_CONV_HEADER: &str = "\
SELECT id, conv_type, title, avatar_media_id, head_seq_id, timeline_epoch,
       last_message_at, created_at
FROM conversations
WHERE id = $1";

const SQL_SELECT_CONV_MEMBERS: &str = "\
SELECT cm.user_id, u.username, u.display_name, u.avatar_media_id, cm.role, cm.joined_at
FROM conversation_members cm
INNER JOIN users u ON u.id = cm.user_id
WHERE cm.conversation_id = $1
ORDER BY cm.joined_at ASC, cm.user_id ASC";

const SQL_LOCK_GROUP_AND_CALLER_ROLE: &str = "\
SELECT c.conv_type, cm.role
FROM conversation_members cm
INNER JOIN conversations c ON c.id = cm.conversation_id
WHERE cm.conversation_id = $1 AND cm.user_id = $2
FOR UPDATE OF c";

#[derive(Debug, FromRow)]
pub(super) struct ConvHeaderRow {
    pub(super) id: Uuid,
    pub(super) conv_type: String,
    pub(super) title: Option<String>,
    pub(super) avatar_media_id: Option<Uuid>,
    pub(super) head_seq_id: i64,
    pub(super) timeline_epoch: i32,
    pub(super) last_message_at: Option<DateTime<Utc>>,
    pub(super) created_at: DateTime<Utc>,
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

pub(super) async fn pg_append_system_event(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    spec: SystemEventSpec<'_>,
    now: DateTime<Utc>,
) -> Result<EmittedSystemEvent, AppError> {
    let (head_seq_id, timeline_epoch): (i64, i32) = sqlx::query_as(SQL_LOCK_CONV_SEQ)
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

    sqlx::query(SQL_ADVANCE_CONV_HEAD_SEQ)
        .bind(spec.conversation_id)
        .bind(next_seq_i64)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    sqlx::query(SQL_INSERT_SYSTEM_GROUP_MESSAGE)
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

pub(super) async fn pg_fetch_detail_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
) -> Result<ConversationDetailDto, AppError> {
    let header = sqlx::query_as::<_, ConvHeaderRow>(SQL_SELECT_CONV_HEADER)
        .bind(conversation_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?
        .ok_or(AppError::Forbidden)?;

    let member_rows = sqlx::query_as::<_, MemberDetailRow>(SQL_SELECT_CONV_MEMBERS)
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

pub(super) async fn pg_lock_group_and_caller_role(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
    caller_id: Uuid,
) -> Result<MemberRoleDto, AppError> {
    let row: Option<(String, String)> = sqlx::query_as(SQL_LOCK_GROUP_AND_CALLER_ROLE)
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

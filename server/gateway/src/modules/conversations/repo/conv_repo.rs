//! `PostgreSQL` queries for conversation CRUD (`list`, `create`, `get`, `update`) (`WP-06`).

use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use crate::modules::blocks::is_blocked_between_pg;
use crate::modules::invites::canonical_direct_pair_key;

use super::super::domain::SystemEventSpec;
use super::super::types::{
    ConversationDetailDto, ConversationSummaryDto, ConversationTypeDto, CreateConversationOutcome,
    MemberRoleDto, MutateConversationOutcome,
};
use super::system_event_repo::{
    ConvHeaderRow, pg_append_system_event, pg_fetch_detail_in_tx, pg_lock_group_and_caller_role,
};

const SQL_LIST_USER_CONVERSATIONS: &str = "\
SELECT c.id, c.conv_type,
       CASE
           WHEN c.conv_type = 'DIRECT' AND c.title IS NULL
           THEN COALESCE(NULLIF(peer_u.display_name, ''), peer_u.username)
           ELSE c.title
       END AS title,
       CASE
           WHEN c.conv_type = 'DIRECT' AND c.avatar_media_id IS NULL
           THEN peer_u.avatar_media_id
           ELSE c.avatar_media_id
       END AS avatar_media_id,
       cm.role AS my_role,
       c.head_seq_id, c.timeline_epoch, c.last_message_at, c.created_at
FROM conversation_members cm
INNER JOIN conversations c ON c.id = cm.conversation_id
LEFT JOIN LATERAL (
    SELECT u.display_name, u.username, u.avatar_media_id
    FROM conversation_members pm
    INNER JOIN users u ON u.id = pm.user_id
    WHERE pm.conversation_id = c.id
      AND pm.user_id <> $1
    ORDER BY pm.joined_at ASC, pm.user_id ASC
    LIMIT 1
) peer_u ON c.conv_type = 'DIRECT'
WHERE cm.user_id = $1
  AND ($2::TIMESTAMPTZ IS NULL OR COALESCE(c.last_message_at, c.created_at) < $2)
ORDER BY COALESCE(c.last_message_at, c.created_at) DESC, c.id DESC
LIMIT $3";

const SQL_CHECK_PEER_ACTIVE: &str = "\
SELECT display_name, username, avatar_media_id FROM users WHERE id = $1 AND status <> 'DELETED'";

const SQL_INSERT_DIRECT_CONV: &str = "\
INSERT INTO conversations (id, conv_type, direct_pair_key, created_by, created_at, updated_at)
VALUES ($1, 'DIRECT', $2, $3, $4, $4)
ON CONFLICT (direct_pair_key) WHERE conv_type = 'DIRECT' DO NOTHING";

const SQL_SELECT_DIRECT_CONV_BY_KEY: &str = "\
SELECT id, conv_type, title, avatar_media_id, head_seq_id, timeline_epoch,
       last_message_at, created_at
FROM conversations
WHERE direct_pair_key = $1";

const SQL_INSERT_MEMBER_IDEMPOTENT: &str = "\
INSERT INTO conversation_members (conversation_id, user_id, role, joined_at)
VALUES ($1, $2, 'MEMBER', $3)
ON CONFLICT (conversation_id, user_id) DO NOTHING";

const SQL_INSERT_GROUP_CONV: &str = "\
INSERT INTO conversations (id, conv_type, title, created_by, created_at, updated_at)
VALUES ($1, 'GROUP', $2, $3, $4, $4)";

const SQL_INSERT_GROUP_OWNER: &str = "\
INSERT INTO conversation_members (conversation_id, user_id, role, joined_at)
VALUES ($1, $2, 'OWNER', $3)";

const SQL_CHECK_MEMBERSHIP: &str = "\
SELECT 1 FROM conversation_members WHERE conversation_id = $1 AND user_id = $2";

const SQL_UPDATE_GROUP_META: &str = "\
UPDATE conversations
SET title = COALESCE($2, title),
    avatar_media_id = COALESCE($3, avatar_media_id),
    updated_at = $4
WHERE id = $1";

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
struct PeerProfileRow {
    display_name: String,
    username: String,
    avatar_media_id: Option<Uuid>,
}

fn resolve_direct_title(
    stored_title: Option<String>,
    display_name: &str,
    username: &str,
) -> Option<String> {
    stored_title.or_else(|| {
        let trimmed = display_name.trim();
        if !trimmed.is_empty() {
            Some(trimmed.to_owned())
        } else if !username.trim().is_empty() {
            Some(username.trim().to_owned())
        } else {
            None
        }
    })
}

pub(super) async fn list_for_user(
    pool: &PgPool,
    user_id: Uuid,
    cursor: Option<DateTime<Utc>>,
    limit: i64,
) -> Result<(Vec<ConversationSummaryDto>, Option<DateTime<Utc>>), AppError> {
    let rows = sqlx::query_as::<_, ConvSummaryRow>(SQL_LIST_USER_CONVERSATIONS)
        .bind(user_id)
        .bind(cursor)
        .bind(limit.saturating_add(1))
        .fetch_all(pool)
        .await
        .map_err(map_sqlx_error)?;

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
    let next_cursor = has_more
        .then(|| {
            conversations
                .last()
                .map(|c| c.last_message_at.unwrap_or(c.created_at))
        })
        .flatten();
    Ok((conversations, next_cursor))
}

pub(super) async fn create_direct(
    pool: &PgPool,
    creator_id: Uuid,
    peer_id: Uuid,
    now: DateTime<Utc>,
) -> Result<CreateConversationOutcome, AppError> {
    if is_blocked_between_pg(pool, creator_id, peer_id).await? {
        return Err(AppError::Forbidden);
    }
    let peer: PeerProfileRow = sqlx::query_as(SQL_CHECK_PEER_ACTIVE)
        .bind(peer_id)
        .fetch_optional(pool)
        .await
        .map_err(map_sqlx_error)?
        .ok_or(AppError::NotFound)?;

    let pair_key = canonical_direct_pair_key(creator_id, peer_id);
    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;

    let inserted = sqlx::query(SQL_INSERT_DIRECT_CONV)
        .bind(Uuid::now_v7())
        .bind(&pair_key)
        .bind(creator_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    let created = inserted.rows_affected() > 0;

    let conv = sqlx::query_as::<_, ConvHeaderRow>(SQL_SELECT_DIRECT_CONV_BY_KEY)
        .bind(&pair_key)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;

    insert_member_rows_in_tx(&mut tx, conv.id, &[creator_id, peer_id], now).await?;
    tx.commit().await.map_err(map_sqlx_error)?;

    Ok(CreateConversationOutcome {
        conversation: ConversationSummaryDto {
            id: conv.id,
            conv_type: ConversationTypeDto::Direct,
            title: resolve_direct_title(conv.title, &peer.display_name, &peer.username),
            avatar_media_id: conv.avatar_media_id.or(peer.avatar_media_id),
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

pub(super) async fn create_group(
    pool: &PgPool,
    creator_id: Uuid,
    title: &str,
    other_member_ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<CreateConversationOutcome, AppError> {
    let conv_id = Uuid::now_v7();
    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;

    insert_group_header_and_members(&mut tx, conv_id, creator_id, title, other_member_ids, now)
        .await?;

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

    tx.commit().await.map_err(map_sqlx_error)?;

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

pub(super) async fn get_detail(
    pool: &PgPool,
    caller_id: Uuid,
    conversation_id: Uuid,
) -> Result<ConversationDetailDto, AppError> {
    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;

    let is_member: Option<(i32,)> = sqlx::query_as(SQL_CHECK_MEMBERSHIP)
        .bind(conversation_id)
        .bind(caller_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    if is_member.is_none() {
        return Err(AppError::Forbidden);
    }

    let detail = pg_fetch_detail_in_tx(&mut tx, conversation_id).await?;
    tx.commit().await.map_err(map_sqlx_error)?;
    Ok(detail)
}

pub(super) async fn fetch_detail_unscoped(
    pool: &PgPool,
    conversation_id: Uuid,
) -> Result<Option<ConversationDetailDto>, AppError> {
    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;
    let detail = match pg_fetch_detail_in_tx(&mut tx, conversation_id).await {
        Ok(d) => Some(d),
        Err(AppError::NotFound) => None,
        Err(err) => return Err(err),
    };
    tx.commit().await.map_err(map_sqlx_error)?;
    Ok(detail)
}

pub(super) async fn update_group(
    pool: &PgPool,
    caller_id: Uuid,
    conversation_id: Uuid,
    title: Option<&str>,
    avatar_media_id: Option<Uuid>,
    now: DateTime<Utc>,
) -> Result<MutateConversationOutcome, AppError> {
    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;

    let role = pg_lock_group_and_caller_role(&mut tx, conversation_id, caller_id).await?;
    if !matches!(role, MemberRoleDto::Owner | MemberRoleDto::Admin) {
        return Err(AppError::Forbidden);
    }

    sqlx::query(SQL_UPDATE_GROUP_META)
        .bind(conversation_id)
        .bind(title)
        .bind(avatar_media_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;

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
    tx.commit().await.map_err(map_sqlx_error)?;

    Ok(MutateConversationOutcome {
        detail,
        events: vec![updated_ev],
    })
}

async fn insert_group_header_and_members(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conv_id: Uuid,
    creator_id: Uuid,
    title: &str,
    other_member_ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(SQL_INSERT_GROUP_CONV)
        .bind(conv_id)
        .bind(title)
        .bind(creator_id)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    sqlx::query(SQL_INSERT_GROUP_OWNER)
        .bind(conv_id)
        .bind(creator_id)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    insert_member_rows_in_tx(tx, conv_id, other_member_ids, now).await
}

async fn insert_member_rows_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conv_id: Uuid,
    member_ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    for &member_id in member_ids {
        sqlx::query(SQL_INSERT_MEMBER_IDEMPOTENT)
            .bind(conv_id)
            .bind(member_id)
            .bind(now)
            .execute(&mut **tx)
            .await
            .map_err(map_sqlx_error)?;
    }
    Ok(())
}

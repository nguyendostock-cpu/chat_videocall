//! `PostgreSQL` queries for group member addition, role updates & successor-safe removal (`WP-06`).

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::domain::{SystemEventSpec, validate_kick_permission};
use super::super::types::{
    EmittedSystemEvent, MAX_GROUP_MEMBERS, MemberRoleDto, MutateConversationOutcome,
};
use super::system_event_repo::{
    pg_append_system_event, pg_fetch_detail_in_tx, pg_lock_group_and_caller_role,
};

const SQL_COUNT_MEMBERS: &str = "\
SELECT COUNT(*) FROM conversation_members WHERE conversation_id = $1";

const SQL_INSERT_MEMBER_IDEMPOTENT: &str = "\
INSERT INTO conversation_members (conversation_id, user_id, role, joined_at)
VALUES ($1, $2, 'MEMBER', $3)
ON CONFLICT (conversation_id, user_id) DO NOTHING";

const SQL_SELECT_MEMBER_ROLE: &str = "\
SELECT role FROM conversation_members WHERE conversation_id = $1 AND user_id = $2";

const SQL_DEMOTE_OWNER_TO_ADMIN: &str = "\
UPDATE conversation_members SET role = 'ADMIN'
WHERE conversation_id = $1 AND user_id = $2";

const SQL_UPDATE_MEMBER_ROLE: &str = "\
UPDATE conversation_members SET role = $3
WHERE conversation_id = $1 AND user_id = $2";

const SQL_DELETE_MEMBER: &str = "\
DELETE FROM conversation_members WHERE conversation_id = $1 AND user_id = $2";

const SQL_COUNT_OTHER_MEMBERS: &str = "\
SELECT COUNT(*) FROM conversation_members
WHERE conversation_id = $1 AND user_id <> $2";

const SQL_PROMOTE_SUCCESSOR_OWNER: &str = "\
UPDATE conversation_members SET role = 'OWNER'
WHERE conversation_id = $1 AND user_id = $2";

pub(super) async fn add_members(
    pool: &PgPool,
    caller_id: Uuid,
    conversation_id: Uuid,
    user_ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<MutateConversationOutcome, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let role = pg_lock_group_and_caller_role(&mut tx, conversation_id, caller_id).await?;
    if !matches!(role, MemberRoleDto::Owner | MemberRoleDto::Admin) {
        return Err(AppError::Forbidden);
    }

    let (current_count,): (i64,) = sqlx::query_as(SQL_COUNT_MEMBERS)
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
        let inserted = sqlx::query(SQL_INSERT_MEMBER_IDEMPOTENT)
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

pub(super) async fn update_member_role(
    pool: &PgPool,
    caller_id: Uuid,
    conversation_id: Uuid,
    target_user_id: Uuid,
    new_role: MemberRoleDto,
    now: DateTime<Utc>,
) -> Result<MutateConversationOutcome, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let caller_role = pg_lock_group_and_caller_role(&mut tx, conversation_id, caller_id).await?;
    if caller_role != MemberRoleDto::Owner {
        return Err(AppError::Forbidden);
    }
    if target_user_id == caller_id {
        return Err(AppError::Conflict {
            message: "Owner must transfer ownership to another member before changing own role"
                .to_owned(),
        });
    }

    ensure_member_exists_in_tx(&mut tx, conversation_id, target_user_id).await?;
    apply_role_change_in_tx(
        &mut tx,
        conversation_id,
        caller_id,
        target_user_id,
        new_role,
    )
    .await?;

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

pub(super) async fn remove_member(
    pool: &PgPool,
    caller_id: Uuid,
    conversation_id: Uuid,
    target_user_id: Uuid,
    successor_user_id: Option<Uuid>,
    now: DateTime<Utc>,
) -> Result<Vec<EmittedSystemEvent>, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let caller_role = pg_lock_group_and_caller_role(&mut tx, conversation_id, caller_id).await?;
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
        verify_kick_target_in_tx(&mut tx, conversation_id, target_user_id, caller_role).await?;
    }

    sqlx::query(SQL_DELETE_MEMBER)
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

async fn ensure_member_exists_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
    target_user_id: Uuid,
) -> Result<(), AppError> {
    let target_exists: Option<(String,)> = sqlx::query_as(SQL_SELECT_MEMBER_ROLE)
        .bind(conversation_id)
        .bind(target_user_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    if target_exists.is_none() {
        return Err(AppError::NotFound);
    }
    Ok(())
}

async fn apply_role_change_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
    caller_id: Uuid,
    target_user_id: Uuid,
    new_role: MemberRoleDto,
) -> Result<(), AppError> {
    if new_role == MemberRoleDto::Owner {
        sqlx::query(SQL_DEMOTE_OWNER_TO_ADMIN)
            .bind(conversation_id)
            .bind(caller_id)
            .execute(&mut **tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }
    sqlx::query(SQL_UPDATE_MEMBER_ROLE)
        .bind(conversation_id)
        .bind(target_user_id)
        .bind(new_role.as_db_str())
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(())
}

async fn verify_kick_target_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
    target_user_id: Uuid,
    caller_role: MemberRoleDto,
) -> Result<(), AppError> {
    let target_role_str: Option<(String,)> = sqlx::query_as(SQL_SELECT_MEMBER_ROLE)
        .bind(conversation_id)
        .bind(target_user_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    let Some((raw_target_role,)) = target_role_str else {
        return Err(AppError::NotFound);
    };
    let target_role = MemberRoleDto::from_db_str(&raw_target_role)?;
    validate_kick_permission(caller_role, target_role)
}

async fn pg_promote_successor_if_needed(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
    caller_id: Uuid,
    successor_user_id: Option<Uuid>,
    now: DateTime<Utc>,
) -> Result<Option<EmittedSystemEvent>, AppError> {
    let (other_count,): (i64,) = sqlx::query_as(SQL_COUNT_OTHER_MEMBERS)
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
    let promoted = sqlx::query(SQL_PROMOTE_SUCCESSOR_OWNER)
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

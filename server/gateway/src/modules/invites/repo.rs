//! `PostgreSQL` persistence repository for `conversation_invites` (`US-005`).

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use chat_common::error::AppError;

use crate::modules::blocks::is_blocked_between_in_tx;

use super::domain::{canonical_direct_pair_key, ensure_invite_redeemable};
use super::types::{InviteType, RedeemOutcome};

const SQL_CHECK_GROUP_INVITE_ROLE: &str = "\
SELECT cm.role
FROM conversation_members cm
JOIN conversations c ON c.id = cm.conversation_id
WHERE cm.conversation_id = $1
  AND cm.user_id = $2
  AND c.conv_type = 'GROUP'";

const SQL_INSERT_INVITE: &str = "\
INSERT INTO conversation_invites (
    id, code, invite_type, conversation_id, created_by, max_uses, expires_at
) VALUES ($1, $2, $3, $4, $5, $6, $7)";

const SQL_LOCK_INVITE_FOR_REDEEM: &str = "\
SELECT id, invite_type, conversation_id, created_by,
       max_uses, used_count, expires_at, revoked_at
FROM conversation_invites
WHERE code = $1
FOR UPDATE";

const SQL_CONSUME_SIGNUP_INVITE: &str = "\
UPDATE conversation_invites
SET used_count = used_count + 1
WHERE code = $1
  AND revoked_at IS NULL
  AND expires_at > $2
  AND (max_uses IS NULL OR used_count < max_uses)
RETURNING id, invite_type, conversation_id";

const SQL_UPSERT_DIRECT_CONVERSATION: &str = "\
INSERT INTO conversations (id, conv_type, direct_pair_key, created_by)
VALUES ($1, 'DIRECT', $2, $3)
ON CONFLICT (direct_pair_key) WHERE conv_type = 'DIRECT' DO NOTHING";

const SQL_SELECT_DIRECT_CONVERSATION_ID: &str = "\
SELECT id FROM conversations WHERE direct_pair_key = $1";

const SQL_INSERT_CONVERSATION_MEMBER: &str = "\
INSERT INTO conversation_members (conversation_id, user_id, role)
VALUES ($1, $2, 'MEMBER')
ON CONFLICT (conversation_id, user_id) DO NOTHING";

const SQL_INCREMENT_INVITE_USED_COUNT: &str = "\
UPDATE conversation_invites SET used_count = used_count + 1 WHERE id = $1";

#[derive(Debug, FromRow)]
struct LockedInviteRow {
    id: Uuid,
    invite_type: String,
    conversation_id: Option<Uuid>,
    created_by: Uuid,
    max_uses: Option<i32>,
    used_count: i32,
    expires_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
}

/// Storage abstraction for `conversation_invites`.
#[async_trait]
pub trait InvitesRepository: Send + Sync + fmt::Debug {
    /// Creates an invite after verifying RBAC (`OWNER`/`ADMIN` for `GROUP_JOIN`).
    async fn create_invite(
        &self,
        creator_id: Uuid,
        invite_type: InviteType,
        conversation_id: Option<Uuid>,
        max_uses: Option<i32>,
        code: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<(), AppError>;

    /// Atomically validates expiry, `max_uses`, and `user_blocks`, then redeems the invite.
    async fn redeem_invite(
        &self,
        redeemer_id: Uuid,
        code: &str,
        now: DateTime<Utc>,
    ) -> Result<RedeemOutcome, AppError>;
}

/// Atomically consumes one use of a valid invite code during gated signup (`ALLOW_PUBLIC_SIGNUP=false`).
///
/// Exposed via `crate::modules::invites` so `modules::auth` never issues raw SQL against
/// `conversation_invites`.
pub async fn consume_signup_invite_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    code: &str,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let consumed: Option<(Uuid, String, Option<Uuid>)> = sqlx::query_as(SQL_CONSUME_SIGNUP_INVITE)
        .bind(code)
        .bind(now)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    if consumed.is_none() {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// PostgreSQL-backed [`InvitesRepository`].
#[derive(Debug, Clone)]
pub struct PgInvitesRepository {
    pool: PgPool,
}

impl PgInvitesRepository {
    /// Creates a new `PostgreSQL` invites repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl InvitesRepository for PgInvitesRepository {
    async fn create_invite(
        &self,
        creator_id: Uuid,
        invite_type: InviteType,
        conversation_id: Option<Uuid>,
        max_uses: Option<i32>,
        code: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<(), AppError> {
        if invite_type == InviteType::GroupJoin {
            verify_group_invite_role(&self.pool, conversation_id, creator_id).await?;
        }

        sqlx::query(SQL_INSERT_INVITE)
            .bind(Uuid::now_v7())
            .bind(code)
            .bind(invite_type.as_str())
            .bind(conversation_id)
            .bind(creator_id)
            .bind(max_uses)
            .bind(expires_at)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(())
    }

    async fn redeem_invite(
        &self,
        redeemer_id: Uuid,
        code: &str,
        now: DateTime<Utc>,
    ) -> Result<RedeemOutcome, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let row: LockedInviteRow = sqlx::query_as(SQL_LOCK_INVITE_FOR_REDEEM)
            .bind(code)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?
            .ok_or(AppError::NotFound)?;

        ensure_invite_redeemable(
            row.revoked_at,
            row.expires_at,
            row.max_uses,
            row.used_count,
            now,
        )?;

        if is_blocked_between_in_tx(&mut tx, redeemer_id, row.created_by).await? {
            return Err(AppError::Forbidden);
        }

        let (conversation_id, conv_type, newly_joined_group) =
            if row.invite_type == InviteType::DirectContact.as_str() {
                redeem_direct_invite(&mut tx, row.id, row.created_by, redeemer_id).await?
            } else {
                redeem_group_invite(&mut tx, row.id, row.conversation_id, redeemer_id).await?
            };

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(RedeemOutcome {
            conversation_id,
            conv_type,
            newly_joined_group,
        })
    }
}

async fn verify_group_invite_role(
    pool: &PgPool,
    conversation_id: Option<Uuid>,
    creator_id: Uuid,
) -> Result<(), AppError> {
    let conv_id = conversation_id.ok_or_else(|| AppError::InvalidInput {
        message: "conversation_id is required for GROUP_JOIN invites".to_owned(),
    })?;
    let role: Option<(String,)> = sqlx::query_as(SQL_CHECK_GROUP_INVITE_ROLE)
        .bind(conv_id)
        .bind(creator_id)
        .fetch_optional(pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    match role.as_ref().map(|(r,)| r.as_str()) {
        Some("OWNER" | "ADMIN") => Ok(()),
        _ => Err(AppError::Forbidden),
    }
}

async fn redeem_direct_invite(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    invite_id: Uuid,
    created_by: Uuid,
    redeemer_id: Uuid,
) -> Result<(Uuid, String, bool), AppError> {
    if redeemer_id == created_by {
        return Err(AppError::InvalidInput {
            message: "Cannot redeem your own direct contact invite".to_owned(),
        });
    }

    let pair_key = canonical_direct_pair_key(created_by, redeemer_id);
    sqlx::query(SQL_UPSERT_DIRECT_CONVERSATION)
        .bind(Uuid::now_v7())
        .bind(&pair_key)
        .bind(created_by)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let (conv_id,): (Uuid,) = sqlx::query_as(SQL_SELECT_DIRECT_CONVERSATION_ID)
        .bind(&pair_key)
        .fetch_one(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    for member_id in [created_by, redeemer_id] {
        sqlx::query(SQL_INSERT_CONVERSATION_MEMBER)
            .bind(conv_id)
            .bind(member_id)
            .execute(&mut **tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }

    sqlx::query(SQL_INCREMENT_INVITE_USED_COUNT)
        .bind(invite_id)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok((conv_id, "DIRECT".to_owned(), false))
}

async fn redeem_group_invite(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    invite_id: Uuid,
    maybe_conv_id: Option<Uuid>,
    redeemer_id: Uuid,
) -> Result<(Uuid, String, bool), AppError> {
    let conv_id = maybe_conv_id.ok_or_else(|| AppError::Conflict {
        message: "Group invite missing target conversation".to_owned(),
    })?;

    let inserted = sqlx::query(SQL_INSERT_CONVERSATION_MEMBER)
        .bind(conv_id)
        .bind(redeemer_id)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let joined = inserted.rows_affected() > 0;
    if joined {
        sqlx::query(SQL_INCREMENT_INVITE_USED_COUNT)
            .bind(invite_id)
            .execute(&mut **tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }

    Ok((conv_id, "GROUP".to_owned(), joined))
}

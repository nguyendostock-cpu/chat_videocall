//! Lock-free, single-roundtrip `PostgreSQL` hot-path queries for message send permission
//! and lightweight member ID listing (`BUG-P1-005`).

use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

const SQL_CHECK_SEND_PERMISSION: &str = "\
SELECT EXISTS (
    SELECT 1
    FROM conversation_members peer
    INNER JOIN user_blocks ub
      ON (ub.blocker_id = $2 AND ub.blocked_id = peer.user_id)
      OR (ub.blocker_id = peer.user_id AND ub.blocked_id = $2)
    WHERE c.conv_type = 'DIRECT'
      AND peer.conversation_id = $1
      AND peer.user_id <> $2
) AS is_direct_blocked
FROM conversation_members cm
INNER JOIN conversations c ON c.id = cm.conversation_id
WHERE cm.conversation_id = $1
  AND cm.user_id = $2";

const SQL_LIST_MEMBER_IDS: &str = "\
SELECT user_id
FROM conversation_members
WHERE conversation_id = $1
  AND EXISTS (
      SELECT 1
      FROM conversation_members
      WHERE conversation_id = $1
        AND user_id = $2
  )
ORDER BY user_id ASC";

/// Checks membership and (for `DIRECT` conversations) bidirectional `user_blocks` in 1 RTT
/// directly against `pool` without opening a transaction or joining `users`.
pub(super) async fn check_send_permission(
    pool: &PgPool,
    sender_id: Uuid,
    conversation_id: Uuid,
) -> Result<(), AppError> {
    let row: Option<(bool,)> = sqlx::query_as(SQL_CHECK_SEND_PERMISSION)
        .bind(conversation_id)
        .bind(sender_id)
        .fetch_optional(pool)
        .await
        .map_err(map_sqlx_error)?;

    match row {
        Some((false,)) => Ok(()),
        Some((true,)) | None => Err(AppError::Forbidden),
    }
}

/// Lists deterministic ascending member IDs of `conversation_id` in 1 RTT only if `caller_id`
/// is a member (returns `AppError::Forbidden` otherwise).
pub(super) async fn list_member_ids(
    pool: &PgPool,
    caller_id: Uuid,
    conversation_id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(SQL_LIST_MEMBER_IDS)
        .bind(conversation_id)
        .bind(caller_id)
        .fetch_all(pool)
        .await
        .map_err(map_sqlx_error)?;

    if rows.is_empty() {
        return Err(AppError::Forbidden);
    }
    Ok(rows.into_iter().map(|(user_id,)| user_id).collect())
}

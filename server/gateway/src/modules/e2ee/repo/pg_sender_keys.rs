//! `PostgreSQL` 18 Sender Key distribution & `conversation_e2ee_state` queries (`US-033`, `WP-37`).

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::super::domain::encode_b64;
use super::super::types::{
    ConversationE2eeState, PendingSenderKeysResponse, ReceivedSenderKeyDistribution,
    SENDER_KEY_TTL_DAYS, ValidatedSenderKeyBatch,
};
use super::pg_repo::ensure_active_device;

const SQL_CHECK_CONVERSATION_MEMBER: &str = "\
SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id = $1 AND user_id = $2)";

const SQL_UPSERT_CONV_E2EE_STATE: &str = "\
INSERT INTO conversation_e2ee_state ( \
    conversation_id, e2ee_enabled, cipher_suite, sframe_enabled, current_sframe_epoch, \
    enabled_by_user_id, enabled_at, updated_at \
) VALUES ( \
    $1, $2, 'SENDER_KEY_CHACHA20_V1', $3, $4, $5, CASE WHEN $2 THEN $6 ELSE NULL END, $6 \
) \
ON CONFLICT (conversation_id) DO UPDATE SET \
    e2ee_enabled = conversation_e2ee_state.e2ee_enabled OR EXCLUDED.e2ee_enabled, \
    sframe_enabled = conversation_e2ee_state.sframe_enabled OR EXCLUDED.sframe_enabled, \
    current_sframe_epoch = GREATEST(conversation_e2ee_state.current_sframe_epoch, EXCLUDED.current_sframe_epoch), \
    enabled_by_user_id = COALESCE(conversation_e2ee_state.enabled_by_user_id, EXCLUDED.enabled_by_user_id), \
    enabled_at = COALESCE(conversation_e2ee_state.enabled_at, EXCLUDED.enabled_at), \
    updated_at = EXCLUDED.updated_at";

const SQL_UPSERT_SENDER_KEY: &str = "\
INSERT INTO e2ee_sender_key_distributions ( \
    conversation_id, sender_user_id, sender_device_id, recipient_user_id, recipient_device_id, \
    key_generation, sframe_epoch, encrypted_payload, created_at, expires_at \
) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
ON CONFLICT (conversation_id, sender_device_id, recipient_device_id, key_generation) DO UPDATE SET \
    sframe_epoch = EXCLUDED.sframe_epoch, \
    encrypted_payload = EXCLUDED.encrypted_payload, \
    created_at = EXCLUDED.created_at, \
    expires_at = EXCLUDED.expires_at";

const SQL_SELECT_CONV_E2EE_STATE: &str = "\
SELECT e2ee_enabled, sframe_enabled, current_sframe_epoch \
FROM conversation_e2ee_state \
WHERE conversation_id = $1";

const SQL_SELECT_PENDING_SENDER_KEYS: &str = "\
SELECT id, sender_user_id, sender_device_id, key_generation, sframe_epoch, encrypted_payload, created_at \
FROM e2ee_sender_key_distributions \
WHERE conversation_id = $1 \
  AND recipient_user_id = $2 \
  AND recipient_device_id = $3 \
  AND id > $4 \
  AND expires_at > $5 \
ORDER BY id ASC \
LIMIT $6";

type SenderKeyRow = (i64, Uuid, Uuid, i32, i32, Vec<u8>, DateTime<Utc>);

pub(super) async fn pg_store_sender_keys(
    pool: &PgPool,
    conversation_id: Uuid,
    sender_user_id: Uuid,
    sender_device_id: Uuid,
    batch: &ValidatedSenderKeyBatch,
    now: DateTime<Utc>,
) -> Result<u32, AppError> {
    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;
    ensure_member(&mut tx, conversation_id, sender_user_id).await?;
    ensure_active_device(&mut tx, sender_device_id, sender_user_id).await?;

    let mut verified_users = HashSet::new();
    verified_users.insert(sender_user_id);
    for item in &batch.distributions {
        if verified_users.insert(item.recipient_user_id) {
            ensure_member(&mut tx, conversation_id, item.recipient_user_id).await?;
        }
        ensure_active_device(&mut tx, item.recipient_device_id, item.recipient_user_id).await?;
    }

    sqlx::query(SQL_UPSERT_CONV_E2EE_STATE)
        .bind(conversation_id)
        .bind(batch.enable_e2ee)
        .bind(batch.enable_sframe)
        .bind(batch.sframe_epoch)
        .bind(sender_user_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;

    let expires_at = now + Duration::days(SENDER_KEY_TTL_DAYS);
    for item in &batch.distributions {
        sqlx::query(SQL_UPSERT_SENDER_KEY)
            .bind(conversation_id)
            .bind(sender_user_id)
            .bind(sender_device_id)
            .bind(item.recipient_user_id)
            .bind(item.recipient_device_id)
            .bind(batch.key_generation)
            .bind(batch.sframe_epoch)
            .bind(&item.encrypted_payload)
            .bind(now)
            .bind(expires_at)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_error)?;
    }

    tx.commit().await.map_err(map_sqlx_error)?;
    Ok(u32::try_from(batch.distributions.len()).unwrap_or(u32::MAX))
}

pub(super) async fn pg_fetch_pending_sender_keys(
    pool: &PgPool,
    conversation_id: Uuid,
    recipient_user_id: Uuid,
    recipient_device_id: Uuid,
    since_id: i64,
    limit: i64,
    now: DateTime<Utc>,
) -> Result<PendingSenderKeysResponse, AppError> {
    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;
    ensure_member(&mut tx, conversation_id, recipient_user_id).await?;

    let state_row: Option<(bool, bool, i32)> = sqlx::query_as(SQL_SELECT_CONV_E2EE_STATE)
        .bind(conversation_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    let (e2ee_enabled, sframe_enabled, epoch) = state_row.unwrap_or((false, false, 1));

    let rows: Vec<SenderKeyRow> = sqlx::query_as(SQL_SELECT_PENDING_SENDER_KEYS)
        .bind(conversation_id)
        .bind(recipient_user_id)
        .bind(recipient_device_id)
        .bind(since_id)
        .bind(now)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;
    tx.commit().await.map_err(map_sqlx_error)?;

    let distributions: Vec<ReceivedSenderKeyDistribution> = rows
        .into_iter()
        .map(
            |(id, sender_uid, sender_did, key_gen, sf_epoch, payload, created_at)| {
                ReceivedSenderKeyDistribution {
                    id: u64::try_from(id).unwrap_or(0),
                    sender_user_id: sender_uid,
                    sender_device_id: sender_did,
                    key_generation: u32::try_from(key_gen).unwrap_or(1),
                    sframe_epoch: u32::try_from(sf_epoch).unwrap_or(1),
                    encrypted_sender_key_b64: encode_b64(&payload),
                    created_at,
                }
            },
        )
        .collect();
    let next_since_id = distributions.last().map(|d| d.id);

    Ok(PendingSenderKeysResponse {
        conversation_id,
        e2ee_enabled,
        sframe_enabled,
        current_sframe_epoch: u32::try_from(epoch).unwrap_or(1),
        distributions,
        next_since_id,
    })
}

pub(super) async fn pg_get_conversation_e2ee_state(
    pool: &PgPool,
    conversation_id: Uuid,
) -> Result<ConversationE2eeState, AppError> {
    let row: Option<(bool, bool, i32)> = sqlx::query_as(SQL_SELECT_CONV_E2EE_STATE)
        .bind(conversation_id)
        .fetch_optional(pool)
        .await
        .map_err(map_sqlx_error)?;
    Ok(match row {
        Some((e2ee_enabled, sframe_enabled, epoch)) => ConversationE2eeState {
            e2ee_enabled,
            sframe_enabled,
            current_sframe_epoch: u32::try_from(epoch).unwrap_or(1),
        },
        None => ConversationE2eeState::default(),
    })
}

async fn ensure_member(
    tx: &mut Transaction<'_, Postgres>,
    conversation_id: Uuid,
    user_id: Uuid,
) -> Result<(), AppError> {
    let (is_member,): (bool,) = sqlx::query_as(SQL_CHECK_CONVERSATION_MEMBER)
        .bind(conversation_id)
        .bind(user_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;
    if !is_member {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

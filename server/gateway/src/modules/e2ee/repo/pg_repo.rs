//! `PostgreSQL` 18 implementation of [`super::E2eeRepository`] (`PreKey` bundles & OPK claim).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::super::domain::encode_b64;
use super::super::types::{
    AllocateE2eeMessageInput, AllocateE2eeMessageResult, ConversationE2eeState,
    DevicePrekeyBundleDto, MAX_UNCLAIMED_OPKS_PER_DEVICE, OneTimePrekeyDto,
    PendingSenderKeysResponse, SignedPrekeyDto, UploadPrekeyBundleOutcome, ValidatedPrekeyBundle,
    ValidatedSenderKeyBatch,
};
use super::E2eeRepository;
use super::pg_messages::pg_allocate_e2ee_message;
use super::pg_sender_keys::{
    pg_fetch_pending_sender_keys, pg_get_conversation_e2ee_state, pg_store_sender_keys,
};

const SQL_CHECK_ACTIVE_DEVICE: &str = "\
SELECT EXISTS( \
    SELECT 1 FROM user_devices \
    WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL \
)";

const SQL_LOCK_IDENTITY_KEY: &str = "\
SELECT identity_sign_pub, identity_dh_pub, key_version \
FROM e2ee_identity_keys \
WHERE user_id = $1 AND device_id = $2 \
FOR UPDATE";

const SQL_UPSERT_IDENTITY_KEY: &str = "\
INSERT INTO e2ee_identity_keys ( \
    user_id, device_id, registration_id, identity_sign_pub, identity_dh_pub, key_version, created_at, updated_at \
) VALUES ($1, $2, $3, $4, $5, $6, $7, $7) \
ON CONFLICT (user_id, device_id) DO UPDATE SET \
    registration_id = EXCLUDED.registration_id, \
    identity_sign_pub = EXCLUDED.identity_sign_pub, \
    identity_dh_pub = EXCLUDED.identity_dh_pub, \
    key_version = EXCLUDED.key_version, \
    updated_at = EXCLUDED.updated_at";

const SQL_DEACTIVATE_OTHER_SPKS: &str = "\
UPDATE e2ee_signed_prekeys \
SET is_active = FALSE \
WHERE user_id = $1 AND device_id = $2 AND is_active = TRUE AND key_id <> $3";

const SQL_UPSERT_SPK: &str = "\
INSERT INTO e2ee_signed_prekeys ( \
    user_id, device_id, key_id, public_key, signature, is_active, created_at \
) VALUES ($1, $2, $3, $4, $5, TRUE, $6) \
ON CONFLICT (user_id, device_id, key_id) DO UPDATE SET \
    public_key = EXCLUDED.public_key, \
    signature = EXCLUDED.signature, \
    is_active = TRUE, \
    created_at = EXCLUDED.created_at";

const SQL_INSERT_OPK: &str = "\
INSERT INTO e2ee_one_time_prekeys (user_id, device_id, key_id, public_key, created_at) \
VALUES ($1, $2, $3, $4, $5) \
ON CONFLICT (user_id, device_id, key_id) DO NOTHING";

const SQL_COUNT_UNCLAIMED_OPKS: &str = "\
SELECT COUNT(*) FROM e2ee_one_time_prekeys \
WHERE user_id = $1 AND device_id = $2 AND claimed_at IS NULL";

const SQL_CHECK_BLOCKED: &str = "\
SELECT EXISTS( \
    SELECT 1 FROM user_blocks \
    WHERE (blocker_id = $1 AND blocked_id = $2) OR (blocker_id = $2 AND blocked_id = $1) \
)";

const SQL_CHECK_USER_EXISTS: &str = "SELECT EXISTS(SELECT 1 FROM users WHERE id = $1)";

const SQL_SELECT_ACTIVE_BUNDLES: &str = "\
SELECT ik.device_id, ik.registration_id, ik.identity_sign_pub, ik.identity_dh_pub, ik.key_version, \
       spk.key_id, spk.public_key, spk.signature \
FROM e2ee_identity_keys ik \
INNER JOIN user_devices ud ON ud.id = ik.device_id AND ud.user_id = ik.user_id AND ud.revoked_at IS NULL \
INNER JOIN e2ee_signed_prekeys spk ON spk.user_id = ik.user_id AND spk.device_id = ik.device_id AND spk.is_active = TRUE \
WHERE ik.user_id = $1 AND ($2::UUID IS NULL OR ik.device_id = $2) \
ORDER BY ik.device_id ASC";

const SQL_CLAIM_ONE_OPK: &str = "\
WITH picked AS ( \
    SELECT key_id FROM e2ee_one_time_prekeys \
    WHERE user_id = $1 AND device_id = $2 AND claimed_at IS NULL \
    ORDER BY key_id ASC \
    FOR UPDATE SKIP LOCKED \
    LIMIT 1 \
) \
UPDATE e2ee_one_time_prekeys opk \
SET claimed_at = $3, claimed_by_user_id = $4 \
FROM picked \
WHERE opk.user_id = $1 AND opk.device_id = $2 AND opk.key_id = picked.key_id \
RETURNING opk.key_id, opk.public_key";

type ActiveBundleRow = (Uuid, i32, Vec<u8>, Vec<u8>, i32, i32, Vec<u8>, Vec<u8>);

/// `PostgreSQL` 18 E2EE repository (`SQLX_OFFLINE`-safe runtime queries).
#[derive(Debug, Clone)]
pub struct PgE2eeRepository {
    pool: PgPool,
}

impl PgE2eeRepository {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl E2eeRepository for PgE2eeRepository {
    async fn upsert_prekey_bundle(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        bundle: &ValidatedPrekeyBundle,
        now: DateTime<Utc>,
    ) -> Result<UploadPrekeyBundleOutcome, AppError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx_error)?;
        ensure_active_device(&mut tx, device_id, user_id).await?;

        let existing: Option<(Vec<u8>, Vec<u8>, i32)> = sqlx::query_as(SQL_LOCK_IDENTITY_KEY)
            .bind(user_id)
            .bind(device_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx_error)?;

        let (key_version, identity_key_changed) = match existing {
            Some((old_sign, old_dh, old_ver))
                if old_sign.as_slice() != bundle.identity_sign_pub.as_slice()
                    || old_dh.as_slice() != bundle.identity_dh_pub.as_slice() =>
            {
                (old_ver.saturating_add(1), true)
            }
            Some((_, _, old_ver)) => (old_ver, false),
            None => (1, false),
        };

        upsert_identity_and_spk(&mut tx, user_id, device_id, bundle, key_version, now).await?;
        let available_opks =
            insert_opks_with_quota(&mut tx, user_id, device_id, bundle, now).await?;
        tx.commit().await.map_err(map_sqlx_error)?;

        Ok(UploadPrekeyBundleOutcome {
            identity_key_version: u32::try_from(key_version).unwrap_or(1),
            identity_key_changed,
            signed_prekey_id: u32::try_from(bundle.spk_key_id).unwrap_or(0),
            available_one_time_prekeys: available_opks,
            updated_at: now,
        })
    }

    async fn fetch_user_prekey_bundles(
        &self,
        requester_user_id: Uuid,
        target_user_id: Uuid,
        filter_device_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<Vec<DevicePrekeyBundleDto>, AppError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx_error)?;
        if requester_user_id != target_user_id {
            let (blocked,): (bool,) = sqlx::query_as(SQL_CHECK_BLOCKED)
                .bind(requester_user_id)
                .bind(target_user_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(map_sqlx_error)?;
            if blocked {
                return Err(AppError::Forbidden);
            }
        }
        let (exists,): (bool,) = sqlx::query_as(SQL_CHECK_USER_EXISTS)
            .bind(target_user_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(map_sqlx_error)?;
        if !exists {
            return Err(AppError::NotFound);
        }

        let rows: Vec<ActiveBundleRow> = sqlx::query_as(SQL_SELECT_ACTIVE_BUNDLES)
            .bind(target_user_id)
            .bind(filter_device_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(map_sqlx_error)?;

        let mut devices = Vec::with_capacity(rows.len());
        for (dev_id, reg_id, id_sign, id_dh, key_ver, spk_id, spk_pub, spk_sig) in rows {
            let claimed: Option<(i32, Vec<u8>)> = sqlx::query_as(SQL_CLAIM_ONE_OPK)
                .bind(target_user_id)
                .bind(dev_id)
                .bind(now)
                .bind(requester_user_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_sqlx_error)?;

            devices.push(DevicePrekeyBundleDto {
                device_id: dev_id,
                registration_id: u32::try_from(reg_id).unwrap_or(1),
                identity_key_pub_b64: encode_b64(&id_sign),
                identity_dh_pub_b64: encode_b64(&id_dh),
                identity_key_version: u32::try_from(key_ver).unwrap_or(1),
                signed_prekey: SignedPrekeyDto {
                    key_id: u32::try_from(spk_id).unwrap_or(0),
                    public_key_b64: encode_b64(&spk_pub),
                    signature_b64: encode_b64(&spk_sig),
                },
                one_time_prekey: claimed.map(|(opk_id, opk_pub)| OneTimePrekeyDto {
                    key_id: u32::try_from(opk_id).unwrap_or(0),
                    public_key_b64: encode_b64(&opk_pub),
                }),
            });
        }
        tx.commit().await.map_err(map_sqlx_error)?;
        Ok(devices)
    }

    async fn store_sender_key_distributions(
        &self,
        conversation_id: Uuid,
        sender_user_id: Uuid,
        sender_device_id: Uuid,
        batch: &ValidatedSenderKeyBatch,
        now: DateTime<Utc>,
    ) -> Result<u32, AppError> {
        pg_store_sender_keys(
            &self.pool,
            conversation_id,
            sender_user_id,
            sender_device_id,
            batch,
            now,
        )
        .await
    }

    async fn fetch_pending_sender_keys(
        &self,
        conversation_id: Uuid,
        recipient_user_id: Uuid,
        recipient_device_id: Uuid,
        since_id: i64,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<PendingSenderKeysResponse, AppError> {
        pg_fetch_pending_sender_keys(
            &self.pool,
            conversation_id,
            recipient_user_id,
            recipient_device_id,
            since_id,
            limit,
            now,
        )
        .await
    }

    async fn get_conversation_e2ee_state(
        &self,
        conversation_id: Uuid,
    ) -> Result<ConversationE2eeState, AppError> {
        pg_get_conversation_e2ee_state(&self.pool, conversation_id).await
    }

    async fn allocate_e2ee_message(
        &self,
        input: &AllocateE2eeMessageInput,
    ) -> Result<AllocateE2eeMessageResult, AppError> {
        pg_allocate_e2ee_message(&self.pool, input).await
    }
}

pub(super) async fn ensure_active_device(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    user_id: Uuid,
) -> Result<(), AppError> {
    let (active,): (bool,) = sqlx::query_as(SQL_CHECK_ACTIVE_DEVICE)
        .bind(device_id)
        .bind(user_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;
    if !active {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

async fn upsert_identity_and_spk(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    device_id: Uuid,
    bundle: &ValidatedPrekeyBundle,
    key_version: i32,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(SQL_UPSERT_IDENTITY_KEY)
        .bind(user_id)
        .bind(device_id)
        .bind(bundle.registration_id)
        .bind(bundle.identity_sign_pub.as_slice())
        .bind(bundle.identity_dh_pub.as_slice())
        .bind(key_version)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    sqlx::query(SQL_DEACTIVATE_OTHER_SPKS)
        .bind(user_id)
        .bind(device_id)
        .bind(bundle.spk_key_id)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;

    sqlx::query(SQL_UPSERT_SPK)
        .bind(user_id)
        .bind(device_id)
        .bind(bundle.spk_key_id)
        .bind(bundle.spk_public_key.as_slice())
        .bind(bundle.spk_signature.as_slice())
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;
    Ok(())
}

async fn insert_opks_with_quota(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    device_id: Uuid,
    bundle: &ValidatedPrekeyBundle,
    now: DateTime<Utc>,
) -> Result<u32, AppError> {
    for &(key_id, ref pub_key) in &bundle.one_time_prekeys {
        sqlx::query(SQL_INSERT_OPK)
            .bind(user_id)
            .bind(device_id)
            .bind(key_id)
            .bind(pub_key.as_slice())
            .bind(now)
            .execute(&mut **tx)
            .await
            .map_err(map_sqlx_error)?;
    }
    let (count,): (i64,) = sqlx::query_as(SQL_COUNT_UNCLAIMED_OPKS)
        .bind(user_id)
        .bind(device_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(map_sqlx_error)?;
    let max_i64 = i64::try_from(MAX_UNCLAIMED_OPKS_PER_DEVICE).unwrap_or(200);
    if count > max_i64 {
        return Err(AppError::QuotaExceeded);
    }
    Ok(u32::try_from(count).unwrap_or(0))
}

//! `PostgreSQL` persistence queries for `user_devices` revocations & `revoked_device_events`.

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::types::RevokedDeviceVersion;

const SQL_REVOKE_DEVICE_ON_REUSE: &str = "\
UPDATE user_devices
SET revoked_at = $2,
    refresh_token_hash = NULL,
    session_ver = session_ver + 1
WHERE id = $1";

const SQL_LOGOUT_DEVICE: &str = "\
UPDATE user_devices
SET revoked_at = $3,
    refresh_token_hash = NULL,
    session_ver = session_ver + 1
WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL
RETURNING session_ver - 1";

const SQL_REVOKE_OTHER_DEVICES: &str = "\
UPDATE user_devices
SET revoked_at = $3,
    refresh_token_hash = NULL,
    session_ver = session_ver + 1
WHERE user_id = $1 AND id <> $2 AND revoked_at IS NULL
RETURNING id, session_ver - 1";

const SQL_REVOKE_ALL_DEVICES: &str = "\
UPDATE user_devices
SET revoked_at = $2,
    refresh_token_hash = NULL,
    session_ver = session_ver + 1
WHERE user_id = $1 AND revoked_at IS NULL
RETURNING id, session_ver - 1";

const SQL_INSERT_REVOKED_EVENT: &str = "\
INSERT INTO revoked_device_events (
    device_id, user_id, revoked_session_ver, reason, expires_at
) VALUES ($1, $2, $3, $4, $5)";

pub(super) async fn logout_device(
    pool: &PgPool,
    user_id: Uuid,
    device_id: Uuid,
    now: DateTime<Utc>,
) -> Result<Option<u32>, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let old_ver: Option<(i32,)> = sqlx::query_as(SQL_LOGOUT_DEVICE)
        .bind(device_id)
        .bind(user_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let Some((old_sver_i32,)) = old_ver else {
        return Ok(None);
    };

    insert_revoked_event_in_tx(
        &mut tx,
        device_id,
        user_id,
        old_sver_i32,
        "USER_REVOKED",
        now + ChronoDuration::minutes(15),
    )
    .await?;

    tx.commit()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok(Some(u32::try_from(old_sver_i32).unwrap_or(1)))
}

pub(super) async fn revoke_other_devices_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: Uuid,
    current_device_id: Uuid,
    now: DateTime<Utc>,
) -> Result<Vec<RevokedDeviceVersion>, AppError> {
    let rows: Vec<(Uuid, i32)> = sqlx::query_as(SQL_REVOKE_OTHER_DEVICES)
        .bind(user_id)
        .bind(current_device_id)
        .bind(now)
        .fetch_all(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    record_bulk_revoked_events(tx, user_id, &rows, "PASSWORD_CHANGED", now).await
}

pub(super) async fn revoke_all_devices_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: Uuid,
    now: DateTime<Utc>,
) -> Result<Vec<RevokedDeviceVersion>, AppError> {
    let rows: Vec<(Uuid, i32)> = sqlx::query_as(SQL_REVOKE_ALL_DEVICES)
        .bind(user_id)
        .bind(now)
        .fetch_all(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    record_bulk_revoked_events(tx, user_id, &rows, "PASSWORD_RESET", now).await
}

pub(super) async fn revoke_compromised_device(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    device_id: Uuid,
    user_id: Uuid,
    sver_i32: i32,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(SQL_REVOKE_DEVICE_ON_REUSE)
        .bind(device_id)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    insert_revoked_event_in_tx(
        tx,
        device_id,
        user_id,
        sver_i32,
        "TOKEN_REUSE",
        now + ChronoDuration::minutes(15),
    )
    .await
}

pub(super) async fn insert_revoked_event_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    device_id: Uuid,
    user_id: Uuid,
    sver_i32: i32,
    reason: &str,
    expires_at: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(SQL_INSERT_REVOKED_EVENT)
        .bind(device_id)
        .bind(user_id)
        .bind(sver_i32)
        .bind(reason)
        .bind(expires_at)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(())
}

async fn record_bulk_revoked_events(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: Uuid,
    rows: &[(Uuid, i32)],
    reason: &str,
    now: DateTime<Utc>,
) -> Result<Vec<RevokedDeviceVersion>, AppError> {
    let expires_at = now + ChronoDuration::minutes(15);
    for &(did, sver_i32) in rows {
        insert_revoked_event_in_tx(tx, did, user_id, sver_i32, reason, expires_at).await?;
    }
    Ok(rows
        .iter()
        .map(|&(device_id, sver_i32)| RevokedDeviceVersion {
            device_id,
            session_ver: u32::try_from(sver_i32).unwrap_or(1),
        })
        .collect())
}

//! `PostgreSQL` persistence queries for `user_devices` session upsert & refresh rotation (`WP-02`).

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::domain::constant_time_eq;
use super::super::types::{
    LoginSessionOutcome, LoginSessionParams, RefreshTokenOutcome, RegisterParams,
};
use super::revocations_repo::{insert_revoked_event_in_tx, revoke_compromised_device};

const SQL_RESET_LOGIN_LOCKOUT: &str = "\
UPDATE users
SET failed_login_count = 0, locked_until = NULL, updated_at = $2
WHERE id = $1";

const SQL_LOCK_EXISTING_DEVICE: &str = "\
SELECT session_ver, revoked_at
FROM user_devices
WHERE id = $1 AND user_id = $2
FOR UPDATE";

const SQL_UPDATE_EXISTING_DEVICE: &str = "\
UPDATE user_devices
SET device_name = $2,
    platform = $3,
    app_version = $4,
    session_ver = $5,
    refresh_token_hash = $6,
    refresh_token_family_id = $7,
    refresh_token_expires_at = $8,
    revoked_at = NULL,
    last_seen_at = $9
WHERE id = $1";

const SQL_INSERT_NEW_DEVICE: &str = "\
INSERT INTO user_devices (
    id, user_id, device_name, platform, app_version,
    session_ver, refresh_token_hash, refresh_token_family_id,
    refresh_token_expires_at, last_seen_at
) VALUES ($1, $2, $3, $4, $5, 1, $6, $7, $8, $9)";

const SQL_LOCK_DEVICE_FOR_REFRESH: &str = "\
SELECT user_id, session_ver, refresh_token_hash,
       refresh_token_expires_at, revoked_at
FROM user_devices
WHERE id = $1
FOR UPDATE";

const SQL_UPDATE_REFRESH_TOKEN: &str = "\
UPDATE user_devices
SET refresh_token_hash = $2,
    refresh_token_expires_at = $3,
    last_seen_at = $4
WHERE id = $1";

#[derive(Debug, FromRow)]
struct RefreshDeviceRow {
    user_id: Uuid,
    session_ver: i32,
    refresh_token_hash: Option<Vec<u8>>,
    refresh_token_expires_at: Option<DateTime<Utc>>,
    revoked_at: Option<DateTime<Utc>>,
}

pub(super) async fn insert_initial_device_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    params: &RegisterParams,
) -> Result<(), AppError> {
    sqlx::query(SQL_INSERT_NEW_DEVICE)
        .bind(params.device_id)
        .bind(params.user_id)
        .bind(&params.device_name)
        .bind(&params.platform)
        .bind(&params.app_version)
        .bind(&params.refresh_token_hash)
        .bind(Uuid::now_v7())
        .bind(params.refresh_expires_at)
        .bind(params.now)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(())
}

pub(super) async fn complete_login_session(
    pool: &PgPool,
    params: LoginSessionParams,
) -> Result<LoginSessionOutcome, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    sqlx::query(SQL_RESET_LOGIN_LOCKOUT)
        .bind(params.user_id)
        .bind(params.now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let outcome = match params.requested_device_id {
        Some(req_did) => rotate_or_insert_device_in_tx(&mut tx, req_did, &params).await?,
        None => insert_new_device(&mut tx, &params).await?,
    };

    tx.commit()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(outcome)
}

pub(super) async fn rotate_refresh_token(
    pool: &PgPool,
    device_id: Uuid,
    incoming_hash: &[u8],
    new_hash: &[u8],
    new_expires_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<RefreshTokenOutcome, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let Some(row) = sqlx::query_as::<_, RefreshDeviceRow>(SQL_LOCK_DEVICE_FOR_REFRESH)
        .bind(device_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?
    else {
        return Ok(RefreshTokenOutcome::ExpiredOrMissing);
    };

    if row.revoked_at.is_some() {
        return Ok(RefreshTokenOutcome::AlreadyRevoked);
    }
    let Some(stored_hash) = row.refresh_token_hash else {
        return Ok(RefreshTokenOutcome::ExpiredOrMissing);
    };
    if row.refresh_token_expires_at.is_none_or(|exp| exp <= now) {
        return Ok(RefreshTokenOutcome::ExpiredOrMissing);
    }

    let session_ver = u32::try_from(row.session_ver).unwrap_or(1);
    if !constant_time_eq(&stored_hash, incoming_hash) {
        revoke_compromised_device(&mut tx, device_id, row.user_id, row.session_ver, now).await?;
        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        return Ok(RefreshTokenOutcome::ReusedCompromised {
            user_id: row.user_id,
            revoked_session_ver: session_ver,
        });
    }

    sqlx::query(SQL_UPDATE_REFRESH_TOKEN)
        .bind(device_id)
        .bind(new_hash)
        .bind(new_expires_at)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    tx.commit()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok(RefreshTokenOutcome::Rotated {
        user_id: row.user_id,
        session_ver,
    })
}

async fn rotate_or_insert_device_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    req_did: Uuid,
    params: &LoginSessionParams,
) -> Result<LoginSessionOutcome, AppError> {
    let existing: Option<(i32, Option<DateTime<Utc>>)> = sqlx::query_as(SQL_LOCK_EXISTING_DEVICE)
        .bind(req_did)
        .bind(params.user_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let Some((old_sver_i32, revoked_at)) = existing else {
        return insert_new_device(tx, params).await;
    };

    let next_sver_i32 = old_sver_i32.saturating_add(1);
    let old_sver = u32::try_from(old_sver_i32).unwrap_or(1);
    let next_sver = u32::try_from(next_sver_i32).unwrap_or(2);

    sqlx::query(SQL_UPDATE_EXISTING_DEVICE)
        .bind(req_did)
        .bind(&params.device_name)
        .bind(&params.platform)
        .bind(&params.app_version)
        .bind(next_sver_i32)
        .bind(&params.refresh_token_hash)
        .bind(Uuid::now_v7())
        .bind(params.refresh_expires_at)
        .bind(params.now)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    if revoked_at.is_none() {
        insert_revoked_event_in_tx(
            tx,
            req_did,
            params.user_id,
            old_sver_i32,
            "USER_REVOKED",
            params.now + ChronoDuration::minutes(15),
        )
        .await?;
    }

    Ok(LoginSessionOutcome {
        device_id: req_did,
        session_ver: next_sver,
        superseded_session_ver: revoked_at.is_none().then_some(old_sver),
    })
}

async fn insert_new_device(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    params: &LoginSessionParams,
) -> Result<LoginSessionOutcome, AppError> {
    let device_id = Uuid::now_v7();
    sqlx::query(SQL_INSERT_NEW_DEVICE)
        .bind(device_id)
        .bind(params.user_id)
        .bind(&params.device_name)
        .bind(&params.platform)
        .bind(&params.app_version)
        .bind(&params.refresh_token_hash)
        .bind(Uuid::now_v7())
        .bind(params.refresh_expires_at)
        .bind(params.now)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok(LoginSessionOutcome {
        device_id,
        session_ver: 1,
        superseded_session_ver: None,
    })
}

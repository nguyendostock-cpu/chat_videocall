//! `PostgreSQL` persistence queries for `users` and `password_reset_tokens` (`WP-02`).

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;

use crate::modules::invites::consume_signup_invite_in_tx;

use super::super::domain::progressive_lockout_secs;
use super::super::types::{AuthUserDto, LoginUserRecord, RegisterParams, RevokedDeviceVersion};
use super::revocations_repo::{revoke_all_devices_in_tx, revoke_other_devices_in_tx};
use super::sessions_repo::insert_initial_device_in_tx;

const SQL_INSERT_USER: &str = "\
INSERT INTO users (id, username, email, password_hash, display_name, status)
VALUES ($1, $2, $3, $4, $5, 'ACTIVE')
RETURNING id, username, email, display_name, avatar_media_id, created_at";

const SQL_FIND_USER_FOR_LOGIN: &str = "\
SELECT id, username, email, display_name, avatar_media_id,
       password_hash, status, failed_login_count, locked_until, created_at
FROM users
WHERE status <> 'DELETED'
  AND (LOWER(username) = LOWER($1) OR LOWER(email) = LOWER($1))
LIMIT 1";

const SQL_LOCK_FAILED_LOGIN_COUNT: &str = "\
SELECT failed_login_count FROM users WHERE id = $1 FOR UPDATE";

const SQL_UPDATE_FAILED_LOGIN: &str = "\
UPDATE users
SET failed_login_count = $2,
    locked_until = $3,
    updated_at = $4
WHERE id = $1";

const SQL_GET_PASSWORD_HASH: &str = "\
SELECT password_hash FROM users WHERE id = $1 AND status = 'ACTIVE'";

const SQL_UPDATE_USER_PASSWORD: &str = "\
UPDATE users
SET password_hash = $2, updated_at = $3
WHERE id = $1 AND status = 'ACTIVE'";

const SQL_FIND_ACTIVE_USER_BY_EMAIL: &str = "\
SELECT id FROM users WHERE LOWER(email) = LOWER($1) AND status = 'ACTIVE' LIMIT 1";

const SQL_INSERT_EMAIL_RESET_TOKEN: &str = "\
INSERT INTO password_reset_tokens (id, user_id, token_hash, issued_via, expires_at)
VALUES ($1, $2, $3, 'EMAIL', $4)";

const SQL_CONSUME_RESET_TOKEN: &str = "\
UPDATE password_reset_tokens
SET used_at = $2
WHERE token_hash = $1 AND used_at IS NULL AND expires_at > $2
RETURNING user_id";

const SQL_RESET_USER_PASSWORD: &str = "\
UPDATE users
SET password_hash = $2,
    failed_login_count = 0,
    locked_until = NULL,
    updated_at = $3
WHERE id = $1 AND status = 'ACTIVE'";

pub(super) async fn register_user(
    pool: &PgPool,
    params: RegisterParams,
) -> Result<AuthUserDto, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    if params.require_valid_invite {
        let code = params.invite_code.as_deref().ok_or(AppError::Forbidden)?;
        consume_signup_invite_in_tx(&mut tx, code, params.now).await?;
    }

    let user: AuthUserDto = sqlx::query_as(SQL_INSERT_USER)
        .bind(params.user_id)
        .bind(&params.username)
        .bind(&params.email)
        .bind(&params.password_hash)
        .bind(&params.display_name)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_pg_storage_err)?;

    insert_initial_device_in_tx(&mut tx, &params).await?;

    tx.commit()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok(user)
}

pub(super) async fn find_user_for_login(
    pool: &PgPool,
    identifier: &str,
) -> Result<Option<LoginUserRecord>, AppError> {
    sqlx::query_as::<_, LoginUserRecord>(SQL_FIND_USER_FOR_LOGIN)
        .bind(identifier)
        .fetch_optional(pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
}

pub(super) async fn record_failed_login(
    pool: &PgPool,
    user_id: Uuid,
    now: DateTime<Utc>,
) -> Result<(i16, Option<DateTime<Utc>>), AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let current: (i16,) = sqlx::query_as(SQL_LOCK_FAILED_LOGIN_COUNT)
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let next_count = current.0.saturating_add(1);
    let locked_until =
        progressive_lockout_secs(next_count).map(|s| now + ChronoDuration::seconds(s));

    sqlx::query(SQL_UPDATE_FAILED_LOGIN)
        .bind(user_id)
        .bind(next_count)
        .bind(locked_until)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    tx.commit()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok((next_count, locked_until))
}

pub(super) async fn get_password_hash(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Option<String>, AppError> {
    let row: Option<(String,)> = sqlx::query_as(SQL_GET_PASSWORD_HASH)
        .bind(user_id)
        .fetch_optional(pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(row.map(|(h,)| h))
}

pub(super) async fn change_password_and_revoke_others(
    pool: &PgPool,
    user_id: Uuid,
    current_device_id: Uuid,
    new_password_hash: &str,
    now: DateTime<Utc>,
) -> Result<Vec<RevokedDeviceVersion>, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    sqlx::query(SQL_UPDATE_USER_PASSWORD)
        .bind(user_id)
        .bind(new_password_hash)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let revoked = revoke_other_devices_in_tx(&mut tx, user_id, current_device_id, now).await?;

    tx.commit()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok(revoked)
}

pub(super) async fn create_email_reset_token(
    pool: &PgPool,
    email: &str,
    token_hash: &[u8],
    expires_at: DateTime<Utc>,
) -> Result<Option<Uuid>, AppError> {
    let user: Option<(Uuid,)> = sqlx::query_as(SQL_FIND_ACTIVE_USER_BY_EMAIL)
        .bind(email)
        .fetch_optional(pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let Some((user_id,)) = user else {
        return Ok(None);
    };

    sqlx::query(SQL_INSERT_EMAIL_RESET_TOKEN)
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(token_hash)
        .bind(expires_at)
        .execute(pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok(Some(user_id))
}

pub(super) async fn reset_password_with_token(
    pool: &PgPool,
    token_hash: &[u8],
    new_password_hash: &str,
    now: DateTime<Utc>,
) -> Result<Option<(Uuid, Vec<RevokedDeviceVersion>)>, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let consumed: Option<(Uuid,)> = sqlx::query_as(SQL_CONSUME_RESET_TOKEN)
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let Some((user_id,)) = consumed else {
        return Ok(None);
    };

    sqlx::query(SQL_RESET_USER_PASSWORD)
        .bind(user_id)
        .bind(new_password_hash)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let revoked = revoke_all_devices_in_tx(&mut tx, user_id, now).await?;

    tx.commit()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    Ok(Some((user_id, revoked)))
}

fn map_pg_storage_err(err: sqlx::Error) -> AppError {
    if let Some(db_err) = err.as_database_error()
        && db_err.code().as_deref() == Some("23505")
    {
        return AppError::Conflict {
            message: "Username or email already exists".to_owned(),
        };
    }
    AppError::Storage(Box::new(err))
}

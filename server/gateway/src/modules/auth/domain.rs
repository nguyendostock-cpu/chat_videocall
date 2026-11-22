//! Pure Functional Core for authentication validation, progressive lockout & constant-time checks.

use chrono::{DateTime, Utc};

use chat_common::error::AppError;

use super::types::{MAX_PASSWORD_LEN, MIN_PASSWORD_LEN};

/// Progressive lockout schedule after 5 consecutive failed logins (`US-034`).
#[must_use]
pub const fn progressive_lockout_secs(failed_count: i16) -> Option<i64> {
    match failed_count {
        i16::MIN..=4 => None,
        5 => Some(60),
        6 => Some(300),
        7 => Some(900),
        _ => Some(3_600),
    }
}

/// Constant-time slice equality check for token SHA-256 digests.
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Computes positive retry-after wait seconds when `locked_until > now`.
#[must_use]
pub(crate) fn lockout_wait_secs(locked_until: DateTime<Utc>, now: DateTime<Utc>) -> u64 {
    u64::try_from((locked_until - now).num_seconds().max(1)).unwrap_or(60)
}

/// Validates password length bounds (`10..=1024`).
pub(crate) fn validate_password(password: &str) -> Result<(), AppError> {
    let len = password.chars().count();
    if len < MIN_PASSWORD_LEN || password.len() > MAX_PASSWORD_LEN {
        return Err(AppError::InvalidInput {
            message: format!("password must be at least {MIN_PASSWORD_LEN} characters"),
        });
    }
    Ok(())
}

/// Validates username format (`3..=32` ASCII `[a-zA-Z0-9._-]`).
pub(crate) fn validate_username(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    let valid_len = (3..=32).contains(&trimmed.len());
    let valid_chars = trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid_len || !valid_chars {
        return Err(AppError::InvalidInput {
            message: "username must be 3..=32 ASCII characters [a-zA-Z0-9._-]".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

/// Validates email syntax and maximum length (`<= 255`).
pub(crate) fn validate_email(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    let Some((local, domain)) = trimmed.split_once('@') else {
        return Err(AppError::InvalidInput {
            message: "invalid email format".to_owned(),
        });
    };
    if trimmed.len() > 255
        || local.is_empty()
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || trimmed.contains(char::is_whitespace)
    {
        return Err(AppError::InvalidInput {
            message: "invalid email format".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

/// Validates display name length (`1..=64` Unicode scalar values).
pub(crate) fn validate_display_name(raw: &str) -> Result<String, AppError> {
    let display_name = raw.trim().to_owned();
    if display_name.is_empty() || display_name.chars().count() > 64 {
        return Err(AppError::InvalidInput {
            message: "display_name must be 1..=64 characters".to_owned(),
        });
    }
    Ok(display_name)
}

/// Validates and normalizes `device_name`, `platform`, and `app_version`.
pub(crate) fn validate_device_meta(
    device_name: &str,
    platform: &str,
    app_version: &str,
) -> Result<(String, String, String), AppError> {
    let dname = device_name.trim();
    let ver = app_version.trim();
    if dname.is_empty() || dname.chars().count() > 100 {
        return Err(AppError::InvalidInput {
            message: "device_name must be 1..=100 characters".to_owned(),
        });
    }
    if ver.is_empty() || ver.len() > 32 {
        return Err(AppError::InvalidInput {
            message: "app_version must be 1..=32 characters".to_owned(),
        });
    }
    Ok((
        dname.to_owned(),
        normalize_platform(platform)?,
        ver.to_owned(),
    ))
}

fn normalize_platform(raw: &str) -> Result<String, AppError> {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "WINDOWS" | "MACOS" | "LINUX" | "ANDROID" | "IOS" => Ok(upper),
        _ => Err(AppError::InvalidInput {
            message: "platform must be WINDOWS, MACOS, LINUX, ANDROID, or IOS".to_owned(),
        }),
    }
}

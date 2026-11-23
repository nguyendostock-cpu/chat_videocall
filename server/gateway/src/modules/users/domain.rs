//! Pure Functional Core for user search sanitization and account deletion rules (`US-005`, `US-006`).

use argon2::password_hash::PasswordVerifier as _;
use argon2::password_hash::phc::PasswordHash;
use argon2::{Algorithm, Argon2, Params, Version};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;

const ARGON2_M_COST_KIB: u32 = 32_768;
const ARGON2_T_COST: u32 = 2;
const ARGON2_P_COST: u32 = 1;

/// Escapes SQL `LIKE` wildcard characters (`\`, `%`, `_`) and wraps as a case-folded substring pattern.
#[must_use]
pub fn build_like_search_pattern(raw_query: &str) -> String {
    let lower = raw_query.trim().to_ascii_lowercase();
    let mut escaped = String::with_capacity(lower.len().saturating_add(4));
    for ch in lower.chars() {
        match ch {
            '\\' | '%' | '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            other => escaped.push(other),
        }
    }
    format!("%{escaped}%")
}

/// Generates a deterministic, unique anonymized `(username, email)` pair for a deleted user.
///
/// `username` is strictly 32 ASCII characters matching `^[a-zA-Z0-9._-]{3,32}$`.
#[must_use]
pub fn build_anonymized_identity(user_id: Uuid) -> (String, String) {
    let hex = user_id.as_simple().to_string();
    let prefix: String = hex.chars().take(12).collect();
    let suffix: String = hex.chars().skip(16).take(16).collect();
    let username = format!("del_{prefix}{suffix}");
    let email = format!("deleted_{hex}@deleted.invalid");
    (username, email)
}

/// Selects the deterministic `OWNER` successor in a non-empty group:
/// oldest-joined `ADMIN` first, then oldest-joined `MEMBER`, tie-broken by `user_id ASC`.
#[must_use]
pub fn select_group_successor(
    departing_user_id: Uuid,
    members: &[(Uuid, &str, DateTime<Utc>)],
) -> Option<Uuid> {
    members
        .iter()
        .filter(|&&(uid, _, _)| uid != departing_user_id)
        .min_by_key(|&&(uid, role, joined_at)| {
            let role_rank = u8::from(role != "ADMIN");
            (role_rank, joined_at, uid)
        })
        .map(|&(uid, _, _)| uid)
}

/// Verifies `password` against an Argon2id PHC hash string synchronously.
pub fn verify_argon2_password_sync(password: &str, phc_hash: &str) -> Result<bool, AppError> {
    let parsed = PasswordHash::new(phc_hash).map_err(|err| AppError::Internal(Box::new(err)))?;
    let params = Params::new(ARGON2_M_COST_KIB, ARGON2_T_COST, ARGON2_P_COST, None)
        .map_err(|err| AppError::Internal(Box::new(err)))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    Ok(argon2.verify_password(password.as_bytes(), &parsed).is_ok())
}

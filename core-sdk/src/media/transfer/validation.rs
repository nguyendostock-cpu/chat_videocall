//! Media identifier validation, sandboxed cache path construction, and authoritative TTL/scope
//! resolution (`HRK-W51B-01`, `HRK-W51B-02`).

use std::fs;
use std::path::{Component, Path, PathBuf};

use chrono::DateTime;

use crate::storage::staging_guard::is_symlink_or_reparse;
use crate::storage::{is_path_inside_sandbox, normalize_verbatim_path};
use crate::transport::{CoreErrorCode, TransportError};

use super::MESSAGE_MEDIA_TTL_MS;

/// Maximum permitted length of a `media_id` identifier.
pub const MAX_MEDIA_ID_LEN: usize = 64;

/// Validates that `media_id` has length `1..=64` and contains only ASCII `[A-Za-z0-9_-]`.
///
/// Prevents URL path traversal, query injection, and local filesystem cache escape (`HRK-W51B-01`).
pub fn validate_media_id(media_id: &str) -> Result<(), TransportError> {
    if media_id.is_empty() || media_id.len() > MAX_MEDIA_ID_LEN {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "media_id length must be within 1..=64 characters",
        ));
    }
    let valid_bytes = media_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid_bytes {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "media_id contains disallowed characters",
        ));
    }
    Ok(())
}

/// Resolves `(usage_scope, expires_at_ms)` using server-provided RFC3339 `expires_at` first
/// (`HRK-W51B-02`).
///
/// - When `server_expires_at` parses as RFC3339, always returns `("MESSAGE", Some(ms))` even if
///   `conversation_id` is `None` (pre-sync message media download).
/// - When `server_expires_at` is absent/empty but `conversation_id.is_some()`, falls back to
///   `("MESSAGE", Some(fallback_now_ms + 14d))`.
/// - Returns `("AVATAR", None)` only when both `server_expires_at` and `conversation_id` are absent.
#[must_use]
pub fn resolve_usage_scope_and_expiry(
    server_expires_at: Option<&str>,
    conversation_id: Option<&str>,
    fallback_now_ms: i64,
) -> (String, Option<i64>) {
    let parsed_server_ms = server_expires_at
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.timestamp_millis());
    if let Some(ms) = parsed_server_ms {
        return ("MESSAGE".to_owned(), Some(ms));
    }
    if conversation_id.is_some() {
        return (
            "MESSAGE".to_owned(),
            Some(fallback_now_ms.saturating_add(MESSAGE_MEDIA_TTL_MS)),
        );
    }
    ("AVATAR".to_owned(), None)
}

/// Constructs a file path strictly inside `cache_dir` and verifies canonical root containment
/// plus non-symlink target safety prior to writing (`HRK-W51B-01`).
pub fn build_contained_cache_path(
    cache_dir: &Path,
    file_name: &str,
) -> Result<PathBuf, TransportError> {
    let mut comps = Path::new(file_name).components();
    let Some(Component::Normal(_)) = comps.next() else {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "cache filename must be a single normal path component",
        ));
    };
    if comps.next().is_some() {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "cache filename must not contain path separators",
        ));
    }

    let canon_root = fs::canonicalize(cache_dir)
        .map(|p| normalize_verbatim_path(&p))
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to canonicalize media cache dir: {err}"),
            )
        })?;
    let candidate = cache_dir.join(file_name);
    let parent_canon = candidate
        .parent()
        .and_then(|p| fs::canonicalize(p).ok())
        .map(|p| normalize_verbatim_path(&p));
    if parent_canon.as_deref() != Some(canon_root.as_path()) {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "media cache path escapes sandbox root",
        ));
    }

    if let Ok(meta) = fs::symlink_metadata(&candidate)
        && (is_symlink_or_reparse(&meta)
            || !meta.is_file()
            || !is_path_inside_sandbox(cache_dir, &candidate))
    {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "existing media cache target violates sandbox containment",
        ));
    }

    Ok(candidate)
}

/// Asserts that an existing finalized cache file remains strictly inside `cache_dir`.
pub fn assert_finalized_cache_path(
    cache_dir: &Path,
    final_path: &Path,
) -> Result<(), TransportError> {
    if !is_path_inside_sandbox(cache_dir, final_path) {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "finalized media file escapes cache sandbox",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "validation_tests.rs"]
mod tests;

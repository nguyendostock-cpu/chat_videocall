//! Consent-first client storage cleanup executor (`STO-01/02/03`, ADR-S2).
//!
//! Enforces:
//! - Hard refusal to delete `local_only_over_14d` media without `explicit_permanent_loss_ack`.
//! - All file deletions routed strictly through [`safe_remove_sandboxed_file`].
//! - All DB media cache resets routed through `writer.evict_media_cache_entries(...)`.
//! - Staging cleanup only deletes files strictly inside `staging_dir` older than `1 hour`.
//! - 100% preservation of `messages` and `fts_messages`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use tracing::warn;

use crate::storage::low_disk::is_recoverable_under_14d;
use crate::storage::sandbox_fs::{
    canonical_path_key, collect_sandboxed_files, is_file_older_than_secs,
    safe_remove_sandboxed_file,
};
use crate::storage::storage_breakdown::STAGING_STALE_AGE_SECS;
use crate::storage::{LocalStorage, MediaCacheRow, StorageError};

/// Consent-gated cleanup plan executed by [`execute_local_storage_cleanup`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct StorageCleanupPlan {
    pub clean_orphans_and_temp: bool,
    pub clean_recoverable_media_under_14d: bool,
    pub clean_local_only_media_over_14d: bool,
    pub explicit_permanent_loss_ack: bool,
    pub conversation_id_filter: Option<String>,
}

/// Summary of bytes reclaimed from cache/staging files (`SQLite` vacuum bytes are added by caller).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StorageFileCleanupOutcome {
    pub freed_orphans_bytes: u64,
    pub freed_recoverable_media_bytes: u64,
    pub freed_local_only_media_bytes: u64,
    pub evicted_entries: u64,
}

/// Executes consent-gated file cleanup in `cache_dir` and optional `staging_dir` while
/// preserving 100% of `messages` and `fts_messages`.
pub async fn execute_local_storage_cleanup(
    storage: &LocalStorage,
    cache_dir: &Path,
    staging_dir: Option<&Path>,
    plan: &StorageCleanupPlan,
    now_ms: i64,
) -> Result<StorageFileCleanupOutcome, StorageError> {
    if plan.clean_local_only_media_over_14d && !plan.explicit_permanent_loss_ack {
        return Err(StorageError::InvalidInput(
            "error.storage.permanent_loss_ack_required".to_owned(),
        ));
    }

    let rows = storage.reader().list_all_media_cache().await?;
    let mut outcome = StorageFileCleanupOutcome::default();
    let mut evicted_ids = Vec::new();
    let mut tracked_remaining = HashSet::new();

    for row in &rows {
        let should_evict = should_evict_row(row, plan, now_ms);
        if should_evict {
            let freed = evict_row_sandboxed(cache_dir, row);
            if is_recoverable_under_14d(row, now_ms) {
                outcome.freed_recoverable_media_bytes =
                    outcome.freed_recoverable_media_bytes.saturating_add(freed);
            } else {
                outcome.freed_local_only_media_bytes =
                    outcome.freed_local_only_media_bytes.saturating_add(freed);
            }
            evicted_ids.push(row.media_id.clone());
        } else {
            record_tracked_paths(row, &mut tracked_remaining);
        }
    }

    if !evicted_ids.is_empty() {
        let count = storage
            .writer()
            .evict_media_cache_entries(evicted_ids)
            .await?;
        outcome.evicted_entries = u64::try_from(count).unwrap_or(0);
    }

    if plan.clean_orphans_and_temp {
        let cache_freed = clean_cache_orphans_and_parts(cache_dir, &tracked_remaining);
        let staging_freed = staging_dir.map_or(0, |dir| clean_stale_staging_files(dir, now_ms));
        outcome.freed_orphans_bytes = cache_freed.saturating_add(staging_freed);
    }

    Ok(outcome)
}

fn should_evict_row(row: &MediaCacheRow, plan: &StorageCleanupPlan, now_ms: i64) -> bool {
    if row.pinned {
        return false;
    }
    if row.local_path.is_none() && row.thumbnail_path.is_none() {
        return false;
    }
    if let Some(ref filter_cid) = plan.conversation_id_filter
        && row.conversation_id.as_deref() != Some(filter_cid.as_str())
    {
        return false;
    }
    let recoverable = is_recoverable_under_14d(row, now_ms);
    if recoverable {
        plan.clean_recoverable_media_under_14d
    } else {
        plan.clean_local_only_media_over_14d && plan.explicit_permanent_loss_ack
    }
}

fn evict_row_sandboxed(cache_dir: &Path, row: &MediaCacheRow) -> u64 {
    let mut freed = 0_u64;
    for path_opt in [row.local_path.as_deref(), row.thumbnail_path.as_deref()] {
        let Some(raw) = path_opt else {
            continue;
        };
        match safe_remove_sandboxed_file(cache_dir, Path::new(raw)) {
            Ok(bytes) => freed = freed.saturating_add(bytes),
            Err(_) => {
                warn!(
                    target: "core_sdk::storage::storage_cleanup",
                    media_id = %row.media_id,
                    "skipped deleting legacy media path outside sandbox; DB pointer cleared"
                );
            }
        }
    }
    freed
}

fn record_tracked_paths(row: &MediaCacheRow, tracked: &mut HashSet<String>) {
    for raw in [row.local_path.as_deref(), row.thumbnail_path.as_deref()]
        .into_iter()
        .flatten()
    {
        let p = Path::new(raw);
        let key =
            fs::canonicalize(p).map_or_else(|_| canonical_path_key(p), |c| canonical_path_key(&c));
        tracked.insert(key);
    }
}

fn clean_cache_orphans_and_parts(cache_dir: &Path, tracked_paths: &HashSet<String>) -> u64 {
    let mut freed = 0_u64;
    for path in collect_sandboxed_files(cache_dir) {
        let is_part = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("part"));
        let key = fs::canonicalize(&path)
            .map_or_else(|_| canonical_path_key(&path), |c| canonical_path_key(&c));
        if (is_part || !tracked_paths.contains(&key))
            && let Ok(bytes) = safe_remove_sandboxed_file(cache_dir, &path)
        {
            freed = freed.saturating_add(bytes);
        }
    }
    freed
}

fn clean_stale_staging_files(staging_dir: &Path, now_ms: i64) -> u64 {
    let mut freed = 0_u64;
    for path in collect_sandboxed_files(staging_dir) {
        if is_file_older_than_secs(&path, now_ms, STAGING_STALE_AGE_SECS)
            && let Ok(bytes) = safe_remove_sandboxed_file(staging_dir, &path)
        {
            freed = freed.saturating_add(bytes);
        }
    }
    freed
}

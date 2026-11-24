//! Low-Disk `< 50 MiB` LRU `media_cache` eviction engine (`US-031` AC#3, `ADR-010`).
//!
//! Evicts temporary media/thumbnail files in LRU order while preserving 100% of text messages
//! in `SQLite` and emitting a clear warning payload for UI banners.

use std::fs;
use std::path::Path;

use tracing::warn;

use crate::storage::{LocalStorage, MediaCacheRow, StorageError};

/// Mandatory low-disk threshold (`50 MiB` per `US-031` AC#3).
pub const LOW_DISK_THRESHOLD_BYTES: u64 = 50 * 1024 * 1024;

/// Default target available space after LRU eviction (`64 MiB` hysteresis to avoid thrashing).
pub const DEFAULT_EVICTION_TARGET_FREE_BYTES: u64 = 64 * 1024 * 1024;

/// Bounded maximum number of `media_cache` rows inspected per eviction pass.
pub const DEFAULT_MAX_EVICT_PER_PASS: usize = 500;

/// User-facing localization hint key when low-disk eviction freed temporary media files.
pub const HINT_LOW_DISK_MEDIA_EVICTED: &str = "storage.low_disk_media_evicted";

/// User-facing localization hint key when disk remains below threshold even after eviction.
pub const HINT_LOW_DISK_CRITICAL: &str = "storage.low_disk_critical";

/// Policy governing automatic LRU `media_cache` eviction under low device storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LowDiskPolicy {
    /// Free space threshold below which eviction triggers (default `50 MiB`).
    pub threshold_bytes: u64,
    /// Target free space to restore during eviction (default `64 MiB`).
    pub target_free_bytes: u64,
    /// Hard upper bound on `media_cache` entries processed in a single pass.
    pub max_evict_per_pass: usize,
}

impl Default for LowDiskPolicy {
    fn default() -> Self {
        Self {
            threshold_bytes: LOW_DISK_THRESHOLD_BYTES,
            target_free_bytes: DEFAULT_EVICTION_TARGET_FREE_BYTES,
            max_evict_per_pass: DEFAULT_MAX_EVICT_PER_PASS,
        }
    }
}

/// Pure-domain representation of a `READY` cached media item eligible for LRU eviction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LruMediaCandidate {
    pub media_id: String,
    pub size_bytes: u64,
    pub last_accessed_at_ms: i64,
    pub local_path: Option<String>,
    pub thumbnail_path: Option<String>,
}

/// Structured warning emitted when free disk space drops below [`LOW_DISK_THRESHOLD_BYTES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LowDiskWarning {
    pub available_bytes_before: u64,
    pub available_bytes_after: u64,
    pub threshold_bytes: u64,
    pub evicted_entries: usize,
    pub freed_bytes: u64,
    pub still_low: bool,
    pub user_hint_key: &'static str,
    pub message: String,
}

/// Functional Core: selects the oldest-accessed cached media entries needed to raise free space
/// from `available_bytes` up to `policy.target_free_bytes` (returns empty if disk is healthy).
#[must_use]
pub fn plan_lru_eviction(
    candidates: &[LruMediaCandidate],
    available_bytes: u64,
    policy: LowDiskPolicy,
) -> Vec<LruMediaCandidate> {
    if available_bytes >= policy.threshold_bytes || policy.max_evict_per_pass == 0 {
        return Vec::new();
    }

    let mut ordered = candidates.to_vec();
    ordered.sort_by(|a, b| {
        a.last_accessed_at_ms
            .cmp(&b.last_accessed_at_ms)
            .then_with(|| a.media_id.cmp(&b.media_id))
    });

    let target = policy.target_free_bytes.max(policy.threshold_bytes);
    let mut projected_free = available_bytes;
    let mut selected = Vec::new();

    for item in ordered.into_iter().take(policy.max_evict_per_pass) {
        if projected_free >= target {
            break;
        }
        projected_free = projected_free.saturating_add(item.size_bytes);
        selected.push(item);
    }
    selected
}

/// Imperative Shell: inspects `available_bytes` against `policy.threshold_bytes`; if low,
/// removes the oldest LRU temporary media & thumbnail files on disk and resets their
/// `media_cache` entries while preserving 100% of text messages in `SQLite`.
pub async fn evict_lru_media_if_low_disk(
    storage: &LocalStorage,
    available_bytes: u64,
    policy: LowDiskPolicy,
) -> Result<Option<LowDiskWarning>, StorageError> {
    if available_bytes >= policy.threshold_bytes {
        return Ok(None);
    }

    let limit = u32::try_from(policy.max_evict_per_pass.max(1)).unwrap_or(500);
    let ready_rows = storage.reader().list_lru_ready_media(limit).await?;
    let candidates: Vec<LruMediaCandidate> = ready_rows.iter().map(row_to_candidate).collect();
    let planned = plan_lru_eviction(&candidates, available_bytes, policy);

    let mut freed_bytes: u64 = 0;
    let mut evicted_ids = Vec::with_capacity(planned.len());

    for item in &planned {
        let mut item_freed = remove_cached_file(item.local_path.as_deref());
        item_freed = item_freed.saturating_add(remove_cached_file(item.thumbnail_path.as_deref()));
        // If files were already pruned externally, fall back to tracked size only when > 0 freed.
        freed_bytes = freed_bytes.saturating_add(item_freed);
        evicted_ids.push(item.media_id.clone());
    }

    let evicted_entries = if evicted_ids.is_empty() {
        0
    } else {
        storage
            .writer()
            .evict_media_cache_entries(evicted_ids)
            .await?
    };

    let available_bytes_after = available_bytes.saturating_add(freed_bytes);
    let still_low = available_bytes_after < policy.threshold_bytes;
    let user_hint_key = if still_low {
        HINT_LOW_DISK_CRITICAL
    } else {
        HINT_LOW_DISK_MEDIA_EVICTED
    };
    let message = format_low_disk_message(evicted_entries, freed_bytes, still_low);

    warn!(
        target: "core_sdk::storage::low_disk",
        available_bytes_before = available_bytes,
        available_bytes_after,
        evicted_entries,
        freed_bytes,
        still_low,
        "low disk threshold (< 50 MiB) triggered LRU media cache eviction"
    );

    Ok(Some(LowDiskWarning {
        available_bytes_before: available_bytes,
        available_bytes_after,
        threshold_bytes: policy.threshold_bytes,
        evicted_entries,
        freed_bytes,
        still_low,
        user_hint_key,
        message,
    }))
}

fn row_to_candidate(row: &MediaCacheRow) -> LruMediaCandidate {
    let tracked = u64::try_from(row.size_bytes.max(0)).unwrap_or(0);
    let disk_size = file_size_or_zero(row.local_path.as_deref())
        .saturating_add(file_size_or_zero(row.thumbnail_path.as_deref()));
    LruMediaCandidate {
        media_id: row.media_id.clone(),
        size_bytes: disk_size.max(tracked),
        last_accessed_at_ms: row.last_accessed_at_ms,
        local_path: row.local_path.clone(),
        thumbnail_path: row.thumbnail_path.clone(),
    }
}

fn file_size_or_zero(path_opt: Option<&str>) -> u64 {
    let Some(raw) = path_opt else {
        return 0;
    };
    fs::metadata(Path::new(raw)).map_or(0, |meta| meta.len())
}

fn remove_cached_file(path_opt: Option<&str>) -> u64 {
    let Some(raw) = path_opt else {
        return 0;
    };
    let path = Path::new(raw);
    let size = fs::metadata(path).map_or(0, |meta| meta.len());
    if path.exists() && fs::remove_file(path).is_ok() {
        size
    } else {
        0
    }
}

fn format_low_disk_message(evicted_entries: usize, freed_bytes: u64, still_low: bool) -> String {
    let megabytes = freed_bytes / (1024 * 1024);
    let rem_kib = (freed_bytes % (1024 * 1024)) / 1024;
    if still_low {
        format!(
            "Low device storage (< 50 MiB): cleared {evicted_entries} cached media items \
             ({megabytes} MiB {rem_kib} KiB freed), all text messages preserved; free more space."
        )
    } else {
        format!(
            "Low device storage (< 50 MiB) recovered: cleared {evicted_entries} cached media items \
             ({megabytes} MiB {rem_kib} KiB freed); all text messages preserved."
        )
    }
}

#[cfg(test)]
#[path = "low_disk_tests.rs"]
mod tests;

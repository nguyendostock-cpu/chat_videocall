//! 100% read-only client storage breakdown inspection (`STO-05`, `STO-08`, ADR-S2).
//!
//! Measures `chat_core.db` + `-wal` + `-shm` + `.keymeta`, `PRAGMA freelist_count`, categorized
//! media cache bytes, per-conversation usage, `.part` / stale staging files (`> 1h`),
//! `recoverable_under_14d` vs `local_only_over_14d`, and 3-tier alert classification.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::storage::low_disk::{LOW_DISK_THRESHOLD_BYTES, is_recoverable_under_14d};
use crate::storage::sandbox_fs::{
    canonical_path_key, collect_sandboxed_files, is_file_older_than_secs, is_path_inside_sandbox,
};
use crate::storage::vfs_crypto::keymeta_path_for;
use crate::storage::{LocalStorage, MediaCacheRow, StorageError};

/// Warning alert threshold (`200 MiB`).
pub const STORAGE_WARNING_THRESHOLD_BYTES: u64 = 200 * 1024 * 1024;
/// Info alert threshold (`500 MiB`).
pub const STORAGE_INFO_THRESHOLD_BYTES: u64 = 500 * 1024 * 1024;
/// Default media cache quota (`500 MiB` = `524_288_000` bytes).
pub const DEFAULT_MEDIA_CACHE_QUOTA_BYTES: u64 = 524_288_000;
/// Headroom safety margin (`16 MiB`) added to `2 * (DB + WAL)` for Warning threshold.
pub const STORAGE_HEADROOM_MARGIN_BYTES: u64 = 16 * 1024 * 1024;
/// Minimum age (`1 hour`) before files in `staging_dir` are considered stale/cleanable (`MED-W51-03`).
pub const STAGING_STALE_AGE_SECS: u64 = 3_600;

/// 3-tier storage alert level derived from free space, DB headroom, and cache quota.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageAlertLevel {
    None,
    Info,
    Warning,
    Critical,
}

/// Per-conversation media cache breakdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationStorageUsage {
    pub conversation_id: String,
    pub title: String,
    pub total_bytes: u64,
    pub recoverable_under_14d_bytes: u64,
    pub local_only_over_14d_bytes: u64,
    pub item_count: u64,
}

/// Complete read-only breakdown snapshot of local client storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageBreakdown {
    pub available_bytes: u64,
    pub probe_source: String,
    pub alert_level: StorageAlertLevel,
    pub sqlite_db_bytes: u64,
    pub sqlite_wal_bytes: u64,
    pub sqlite_shm_bytes: u64,
    pub sqlite_keymeta_bytes: u64,
    pub sqlite_reclaimable_bytes: u64,
    pub images_bytes: u64,
    pub videos_bytes: u64,
    pub audio_bytes: u64,
    pub documents_bytes: u64,
    pub thumbnails_bytes: u64,
    pub orphans_and_temp_bytes: u64,
    pub recoverable_under_14d_bytes: u64,
    pub local_only_over_14d_bytes: u64,
    pub total_app_bytes: u64,
    pub media_cache_quota_bytes: u64,
    pub cleanup_mode: String,
    pub per_conversation: Vec<ConversationStorageUsage>,
}

/// Parameters for [`inspect_local_storage_breakdown`].
#[derive(Debug, Clone)]
pub struct StorageInspectParams<'a> {
    pub db_dir: &'a Path,
    pub cache_dir: &'a Path,
    pub staging_dir: Option<&'a Path>,
    pub available_bytes: u64,
    pub probe_source: &'a str,
    pub media_cache_quota_bytes: u64,
    pub cleanup_mode: &'a str,
    pub now_ms: i64,
}

/// Pure classifier for the 3-tier storage alert level (`Critical` / `Warning` / `Info` / `None`).
#[must_use]
pub const fn classify_storage_alert(
    available_bytes: u64,
    sqlite_db_bytes: u64,
    sqlite_wal_bytes: u64,
    total_media_bytes: u64,
    media_cache_quota_bytes: u64,
) -> StorageAlertLevel {
    if available_bytes < LOW_DISK_THRESHOLD_BYTES {
        return StorageAlertLevel::Critical;
    }
    let db_headroom_req = sqlite_db_bytes
        .saturating_add(sqlite_wal_bytes)
        .saturating_mul(2)
        .saturating_add(STORAGE_HEADROOM_MARGIN_BYTES);
    if available_bytes < STORAGE_WARNING_THRESHOLD_BYTES || available_bytes < db_headroom_req {
        return StorageAlertLevel::Warning;
    }
    let over_quota = media_cache_quota_bytes > 0 && total_media_bytes > media_cache_quota_bytes;
    if available_bytes < STORAGE_INFO_THRESHOLD_BYTES || over_quota {
        return StorageAlertLevel::Info;
    }
    StorageAlertLevel::None
}

/// Computes a 100% read-only local storage breakdown (never mutates `SQLite` or removes files).
pub async fn inspect_local_storage_breakdown(
    storage: &LocalStorage,
    params: StorageInspectParams<'_>,
) -> Result<StorageBreakdown, StorageError> {
    let (sqlite_reclaimable_bytes, conv_titles) = read_sqlite_freelist_and_titles(storage).await?;
    let rows = storage.reader().list_all_media_cache().await?;

    let db_path = params.db_dir.join("chat_core.db");
    let sqlite_db_bytes = file_len_or_zero(&db_path);
    let sqlite_wal_bytes = file_len_or_zero(&sidecar_path(&db_path, "-wal"));
    let sqlite_shm_bytes = file_len_or_zero(&sidecar_path(&db_path, "-shm"));
    let sqlite_keymeta_bytes = file_len_or_zero(&keymeta_path_for(&db_path));

    let mut media_acc = MediaUsageAccumulator::default();
    let mut tracked_paths: HashSet<String> = HashSet::new();
    for row in &rows {
        media_acc.accumulate_row(row, params.cache_dir, params.now_ms, &mut tracked_paths);
    }

    let orphans_cache = scan_cache_orphans_and_parts(params.cache_dir, &tracked_paths);
    let stale_staging = params
        .staging_dir
        .map_or(0, |dir| scan_stale_staging_bytes(dir, params.now_ms));
    let orphans_and_temp_bytes = orphans_cache.saturating_add(stale_staging);

    let total_media_bytes = media_acc.total_media_bytes(orphans_and_temp_bytes);
    let total_sqlite_bytes = sqlite_db_bytes
        .saturating_add(sqlite_wal_bytes)
        .saturating_add(sqlite_shm_bytes)
        .saturating_add(sqlite_keymeta_bytes);
    let total_app_bytes = total_sqlite_bytes.saturating_add(total_media_bytes);

    let alert_level = classify_storage_alert(
        params.available_bytes,
        sqlite_db_bytes,
        sqlite_wal_bytes,
        total_media_bytes,
        params.media_cache_quota_bytes,
    );
    let per_conversation = media_acc.take_sorted_conversations(&conv_titles);

    Ok(StorageBreakdown {
        available_bytes: params.available_bytes,
        probe_source: params.probe_source.to_owned(),
        alert_level,
        sqlite_db_bytes,
        sqlite_wal_bytes,
        sqlite_shm_bytes,
        sqlite_keymeta_bytes,
        sqlite_reclaimable_bytes,
        images_bytes: media_acc.images_bytes,
        videos_bytes: media_acc.videos_bytes,
        audio_bytes: media_acc.audio_bytes,
        documents_bytes: media_acc.documents_bytes,
        thumbnails_bytes: media_acc.thumbnails_bytes,
        orphans_and_temp_bytes,
        recoverable_under_14d_bytes: media_acc.recoverable_under_14d_bytes,
        local_only_over_14d_bytes: media_acc.local_only_over_14d_bytes,
        total_app_bytes,
        media_cache_quota_bytes: params.media_cache_quota_bytes,
        cleanup_mode: params.cleanup_mode.to_owned(),
        per_conversation,
    })
}

async fn read_sqlite_freelist_and_titles(
    storage: &LocalStorage,
) -> Result<(u64, HashMap<String, String>), StorageError> {
    storage
        .reader()
        .execute(|conn| {
            let freelist: i64 = conn.pragma_query_value(None, "freelist_count", |r| r.get(0))?;
            let page_size: i64 = conn.pragma_query_value(None, "page_size", |r| r.get(0))?;
            let reclaimable = u64::try_from(freelist.max(0))
                .unwrap_or(0)
                .saturating_mul(u64::try_from(page_size.max(0)).unwrap_or(4_096));

            let mut stmt = conn.prepare_cached("SELECT id, title FROM conversations")?;
            let mut titles = HashMap::new();
            let iter = stmt.query_map([], |r| {
                let id: String = r.get(0)?;
                let title: Option<String> = r.get(1)?;
                Ok((id, title.unwrap_or_default()))
            })?;
            for pair in iter {
                let (id, title) = pair?;
                titles.insert(id, title);
            }
            Ok((reclaimable, titles))
        })
        .await
}

#[derive(Default)]
struct MediaUsageAccumulator {
    images_bytes: u64,
    videos_bytes: u64,
    audio_bytes: u64,
    documents_bytes: u64,
    thumbnails_bytes: u64,
    recoverable_under_14d_bytes: u64,
    local_only_over_14d_bytes: u64,
    per_conv: HashMap<String, (u64, u64, u64, u64)>,
}

impl MediaUsageAccumulator {
    fn accumulate_row(
        &mut self,
        row: &MediaCacheRow,
        cache_dir: &Path,
        now_ms: i64,
        tracked_paths: &mut HashSet<String>,
    ) {
        let main_bytes =
            measure_sandboxed_entry(cache_dir, row.local_path.as_deref(), tracked_paths);
        let thumb_bytes =
            measure_sandboxed_entry(cache_dir, row.thumbnail_path.as_deref(), tracked_paths);
        let row_total = main_bytes.saturating_add(thumb_bytes);
        if row_total == 0 {
            return;
        }

        self.add_by_kind(row, main_bytes);
        self.thumbnails_bytes = self.thumbnails_bytes.saturating_add(thumb_bytes);

        let recoverable = !row.pinned && is_recoverable_under_14d(row, now_ms);
        if !row.pinned {
            if recoverable {
                self.recoverable_under_14d_bytes =
                    self.recoverable_under_14d_bytes.saturating_add(row_total);
            } else {
                self.local_only_over_14d_bytes =
                    self.local_only_over_14d_bytes.saturating_add(row_total);
            }
        }

        if let Some(ref conv_id) = row.conversation_id {
            let entry = self.per_conv.entry(conv_id.clone()).or_insert((0, 0, 0, 0));
            entry.0 = entry.0.saturating_add(row_total);
            if !row.pinned {
                if recoverable {
                    entry.1 = entry.1.saturating_add(row_total);
                } else {
                    entry.2 = entry.2.saturating_add(row_total);
                }
            }
            entry.3 = entry.3.saturating_add(1);
        }
    }

    fn add_by_kind(&mut self, row: &MediaCacheRow, main_bytes: u64) {
        if main_bytes == 0 {
            return;
        }
        let kind = row.media_kind.to_ascii_uppercase();
        let mime = row.mime_type.to_ascii_lowercase();
        if kind == "IMAGE" || mime.starts_with("image/") {
            self.images_bytes = self.images_bytes.saturating_add(main_bytes);
        } else if kind == "VIDEO" || mime.starts_with("video/") {
            self.videos_bytes = self.videos_bytes.saturating_add(main_bytes);
        } else if kind == "AUDIO" || mime.starts_with("audio/") {
            self.audio_bytes = self.audio_bytes.saturating_add(main_bytes);
        } else {
            self.documents_bytes = self.documents_bytes.saturating_add(main_bytes);
        }
    }

    const fn total_media_bytes(&self, orphans_and_temp_bytes: u64) -> u64 {
        self.images_bytes
            .saturating_add(self.videos_bytes)
            .saturating_add(self.audio_bytes)
            .saturating_add(self.documents_bytes)
            .saturating_add(self.thumbnails_bytes)
            .saturating_add(orphans_and_temp_bytes)
    }

    fn take_sorted_conversations(
        &mut self,
        titles: &HashMap<String, String>,
    ) -> Vec<ConversationStorageUsage> {
        let mut list: Vec<ConversationStorageUsage> = std::mem::take(&mut self.per_conv)
            .into_iter()
            .map(
                |(cid, (total, rec, local_only, count))| ConversationStorageUsage {
                    title: titles.get(&cid).cloned().unwrap_or_default(),
                    conversation_id: cid,
                    total_bytes: total,
                    recoverable_under_14d_bytes: rec,
                    local_only_over_14d_bytes: local_only,
                    item_count: count,
                },
            )
            .collect();
        list.sort_by(|a, b| {
            b.total_bytes
                .cmp(&a.total_bytes)
                .then_with(|| a.conversation_id.cmp(&b.conversation_id))
        });
        list
    }
}

fn measure_sandboxed_entry(
    cache_dir: &Path,
    path_opt: Option<&str>,
    tracked_paths: &mut HashSet<String>,
) -> u64 {
    let Some(raw) = path_opt else {
        return 0;
    };
    let path = Path::new(raw);
    if !is_path_inside_sandbox(cache_dir, path) {
        return 0;
    }
    if let Ok(canon) = fs::canonicalize(path) {
        tracked_paths.insert(canonical_path_key(&canon));
    }
    file_len_or_zero(path)
}

pub(crate) fn scan_cache_orphans_and_parts(
    cache_dir: &Path,
    tracked_paths: &HashSet<String>,
) -> u64 {
    let mut total = 0_u64;
    for path in collect_sandboxed_files(cache_dir) {
        let is_part = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("part"));
        let key = fs::canonicalize(&path)
            .map_or_else(|_| canonical_path_key(&path), |c| canonical_path_key(&c));
        if is_part || !tracked_paths.contains(&key) {
            total = total.saturating_add(file_len_or_zero(&path));
        }
    }
    total
}

fn scan_stale_staging_bytes(staging_dir: &Path, now_ms: i64) -> u64 {
    let mut total = 0_u64;
    for path in collect_sandboxed_files(staging_dir) {
        if is_file_older_than_secs(&path, now_ms, STAGING_STALE_AGE_SECS) {
            total = total.saturating_add(file_len_or_zero(&path));
        }
    }
    total
}

fn file_len_or_zero(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| meta.len())
}

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

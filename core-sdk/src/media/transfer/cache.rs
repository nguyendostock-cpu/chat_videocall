//! Local `media_cache` LRU eviction ordered by `idx_media_cache_lru` with 14-day TTL &
//! 5-layer sandbox containment enforcement (`HRK-W51-06`, `STO-02`, `STO-03`).

use std::path::Path;

use chrono::Utc;
use rusqlite::params;
use tracing::{debug, warn};

use crate::storage::{MediaCacheRow, RECOVERABLE_CLOCK_SKEW_BUFFER_MS, safe_remove_sandboxed_file};
use crate::transport::TransportError;

use super::MediaTransferService;

const SQL_SELECT_RECOVERABLE_LRU_CANDIDATES: &str = r"
SELECT media_id, conversation_id, file_name, mime_type, size_bytes,
       width, height, local_path, thumbnail_path, download_status,
       last_accessed_at_ms, media_kind, usage_scope, origin_kind,
       expires_at_ms, sha256_hex, is_encrypted, pinned
FROM media_cache
WHERE download_status = 'READY'
  AND pinned = 0
  AND (usage_scope = 'AVATAR' OR (expires_at_ms IS NOT NULL AND expires_at_ms > ?1))
ORDER BY last_accessed_at_ms ASC, media_id ASC
";

impl MediaTransferService {
    /// Evicts oldest-accessed recoverable (`< 14d` or `AVATAR`) unpinned cached media files in
    /// LRU order (`idx_media_cache_lru`) via [`safe_remove_sandboxed_file`] until at least
    /// `target_free_bytes` have been reclaimed from disk.
    pub async fn evict_lru_cache(&self, target_free_bytes: u64) -> Result<u64, TransportError> {
        self.evict_lru_cache_at(target_free_bytes, Utc::now().timestamp_millis())
            .await
    }

    /// Deterministic-clock variant of [`Self::evict_lru_cache`] for storage policy & tests.
    pub async fn evict_lru_cache_at(
        &self,
        target_free_bytes: u64,
        now_ms: i64,
    ) -> Result<u64, TransportError> {
        if target_free_bytes == 0 {
            return Ok(0);
        }

        let safe_cutoff = now_ms.saturating_add(RECOVERABLE_CLOCK_SKEW_BUFFER_MS);
        let candidates = self.load_recoverable_lru_candidates(safe_cutoff).await?;
        let mut freed = 0_u64;
        let mut evicted_ids = Vec::new();

        for row in candidates {
            if freed >= target_free_bytes {
                break;
            }
            let row_freed = evict_row_files_sandboxed(&self.cache_dir, &row);
            evicted_ids.push(row.media_id);
            freed = freed.saturating_add(row_freed);
        }

        if !evicted_ids.is_empty() {
            let _ = self
                .storage
                .writer()
                .evict_media_cache_entries(evicted_ids)
                .await?;
        }

        debug!(
            target: "core_sdk::media::transfer",
            target_free_bytes,
            freed_bytes = freed,
            "completed recoverable media_cache LRU eviction"
        );
        Ok(freed)
    }

    async fn load_recoverable_lru_candidates(
        &self,
        safe_cutoff_ms: i64,
    ) -> Result<Vec<MediaCacheRow>, TransportError> {
        let rows = self
            .storage
            .reader()
            .execute(move |conn| {
                let mut stmt = conn.prepare_cached(SQL_SELECT_RECOVERABLE_LRU_CANDIDATES)?;
                let mut rows = Vec::new();
                for row in stmt.query_map(params![safe_cutoff_ms], map_media_cache_row)? {
                    rows.push(row?);
                }
                Ok(rows)
            })
            .await?;
        Ok(rows)
    }
}

fn map_media_cache_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MediaCacheRow> {
    let is_encrypted: i64 = r.get(16)?;
    let pinned: i64 = r.get(17)?;
    Ok(MediaCacheRow {
        media_id: r.get(0)?,
        conversation_id: r.get(1)?,
        file_name: r.get(2)?,
        mime_type: r.get(3)?,
        size_bytes: r.get(4)?,
        width: r.get(5)?,
        height: r.get(6)?,
        local_path: r.get(7)?,
        thumbnail_path: r.get(8)?,
        download_status: r.get(9)?,
        last_accessed_at_ms: r.get(10)?,
        media_kind: r.get(11)?,
        usage_scope: r.get(12)?,
        origin_kind: r.get(13)?,
        expires_at_ms: r.get(14)?,
        sha256_hex: r.get(15)?,
        is_encrypted: is_encrypted != 0,
        pinned: pinned != 0,
    })
}

fn evict_row_files_sandboxed(cache_dir: &Path, row: &MediaCacheRow) -> u64 {
    let mut row_freed = 0_u64;
    for path_opt in [row.local_path.as_deref(), row.thumbnail_path.as_deref()] {
        let Some(raw) = path_opt else {
            continue;
        };
        match safe_remove_sandboxed_file(cache_dir, Path::new(raw)) {
            Ok(bytes) => row_freed = row_freed.saturating_add(bytes),
            Err(_) => {
                warn!(
                    target: "core_sdk::media::transfer",
                    media_id = %row.media_id,
                    "skipped deleting legacy media path outside sandbox; DB pointer will be cleared"
                );
            }
        }
    }
    row_freed
}

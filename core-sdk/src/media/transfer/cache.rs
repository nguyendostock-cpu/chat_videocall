//! Local `media_cache` LRU eviction ordered by `idx_media_cache_lru`.

use std::path::Path;

use tokio::fs;
use tracing::debug;

use crate::storage::MediaCacheRow;
use crate::transport::TransportError;

use super::MediaTransferService;

const SQL_SELECT_LRU_CANDIDATES: &str = r"
SELECT media_id, conversation_id, file_name, mime_type, size_bytes,
       width, height, local_path, thumbnail_path, download_status,
       last_accessed_at_ms
FROM media_cache
WHERE download_status = 'READY'
ORDER BY last_accessed_at_ms ASC
";

impl MediaTransferService {
    /// Evicts oldest-accessed cached media files in LRU order (`idx_media_cache_lru`) until at
    /// least `target_free_bytes` have been reclaimed from disk.
    pub async fn evict_lru_cache(&self, target_free_bytes: u64) -> Result<u64, TransportError> {
        if target_free_bytes == 0 {
            return Ok(0);
        }

        let candidates = self.load_lru_candidates().await?;
        let mut freed = 0_u64;

        for mut row in candidates {
            if freed >= target_free_bytes {
                break;
            }
            let row_freed = evict_row_files(&row).await;
            row.local_path = None;
            row.thumbnail_path = None;
            "NOT_DOWNLOADED".clone_into(&mut row.download_status);
            self.storage.writer().upsert_media_cache(row).await?;
            freed = freed.saturating_add(row_freed);
        }

        debug!(
            target: "core_sdk::media::transfer",
            target_free_bytes,
            freed_bytes = freed,
            "completed media_cache LRU eviction"
        );
        Ok(freed)
    }

    async fn load_lru_candidates(&self) -> Result<Vec<MediaCacheRow>, TransportError> {
        let rows = self
            .storage
            .reader()
            .execute(|conn| {
                let mut stmt = conn.prepare_cached(SQL_SELECT_LRU_CANDIDATES)?;
                let mut rows = Vec::new();
                for row in stmt.query_map([], map_media_cache_row)? {
                    rows.push(row?);
                }
                Ok(rows)
            })
            .await?;
        Ok(rows)
    }
}

fn map_media_cache_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MediaCacheRow> {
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
    })
}

async fn evict_row_files(row: &MediaCacheRow) -> u64 {
    let mut row_freed = 0_u64;
    if let Some(ref local) = row.local_path {
        row_freed = row_freed.saturating_add(remove_file_if_exists(Path::new(local)).await);
    }
    if let Some(ref thumb) = row.thumbnail_path {
        row_freed = row_freed.saturating_add(remove_file_if_exists(Path::new(thumb)).await);
    }
    if row_freed == 0 {
        row_freed = u64::try_from(row.size_bytes.max(0)).unwrap_or(0);
    }
    row_freed
}

async fn remove_file_if_exists(path: &Path) -> u64 {
    let size = fs::metadata(path).await.map_or(0, |m| m.len());
    if fs::remove_file(path).await.is_ok() {
        size
    } else {
        0
    }
}

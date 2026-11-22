//! `FTS5` `vi_norm` full-text search queries on [`SqliteReadOnlyPool`] (`US-015`, `MED-G2-04`).

use rusqlite::{Row, params};

use crate::storage::{FtsSearchHit, StorageError, fts_vi};

use super::SqliteReadOnlyPool;

// NOTE: Both queries intentionally use `ORDER BY fts_messages.rowid DESC` so SQLite FTS5
// satisfies the ordering natively via reverse doclist iteration (`INDEX 192:M1`, zero
// `USE TEMP B-TREE FOR ORDER BY`). Without an outer temp-B-tree sort, SQLite filters
// `WHERE` predicates and skips `OFFSET` first, then evaluates `snippet(fts_messages, ...)`
// (and its `vi_norm` C-FFI callback) strictly on the bounded `<= LIMIT` output rows and
// early-terminates the FTS5 scan as soon as `LIMIT` rows are produced (`BUG-P1-002`).
pub(super) const SQL_SEARCH_FTS_IN_CONVERSATION: &str = r"
SELECT m.local_rowid,
       m.server_msg_id,
       m.conversation_id,
       m.timeline_epoch,
       m.seq_id,
       m.sender_id,
       snippet(fts_messages, 0, '<b>', '</b>', '…', 12) AS snippet_html,
       fts_messages.rank AS rank,
       m.created_at_ms
FROM fts_messages
JOIN messages m ON m.local_rowid = fts_messages.rowid
WHERE fts_messages MATCH ?1
  AND m.conversation_id = ?2
  AND m.revoked_at_ms IS NULL
ORDER BY fts_messages.rowid DESC
LIMIT ?3 OFFSET ?4
";

pub(super) const SQL_SEARCH_FTS_GLOBAL: &str = r"
SELECT m.local_rowid,
       m.server_msg_id,
       m.conversation_id,
       m.timeline_epoch,
       m.seq_id,
       m.sender_id,
       snippet(fts_messages, 0, '<b>', '</b>', '…', 12) AS snippet_html,
       fts_messages.rank AS rank,
       m.created_at_ms
FROM fts_messages
JOIN messages m ON m.local_rowid = fts_messages.rowid
WHERE fts_messages MATCH ?1
  AND m.revoked_at_ms IS NULL
ORDER BY fts_messages.rowid DESC
LIMIT ?2 OFFSET ?3
";

impl SqliteReadOnlyPool {
    /// Full-text search powered by `fts_messages` + `vi_norm` tokenizer (`US-015`, `MED-G2-04`).
    ///
    /// Calls [`fts_vi::sanitize_fts5_query`]: if no valid tokens remain (`None`) or `limit == 0`,
    /// returns `Ok(vec![])` immediately in Rust without touching `SQLite`.
    ///
    /// Streams matches in reverse `rowid` (newest-first) order directly from `FTS5` with zero
    /// temporary B-tree sorting so `snippet(fts_messages, ...)` executes strictly on the final
    /// `<= limit` rows (`BUG-P1-002`, `US-015` AC#1 P95 <= 30 ms Desktop / <= 60 ms Mobile).
    pub async fn search_messages_fts(
        &self,
        query: &str,
        conversation_id: Option<String>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<FtsSearchHit>, StorageError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(sanitized) = fts_vi::sanitize_fts5_query(query) else {
            return Ok(Vec::new());
        };

        self.execute(move |conn| {
            let mut hits = Vec::new();
            let lim = i64::from(limit);
            let off = i64::from(offset);

            if let Some(conv_id) = conversation_id {
                let mut stmt = conn.prepare_cached(SQL_SEARCH_FTS_IN_CONVERSATION)?;
                for hit in stmt.query_map(params![sanitized, conv_id, lim, off], map_fts_hit)? {
                    hits.push(hit?);
                }
            } else {
                let mut stmt = conn.prepare_cached(SQL_SEARCH_FTS_GLOBAL)?;
                for hit in stmt.query_map(params![sanitized, lim, off], map_fts_hit)? {
                    hits.push(hit?);
                }
            }

            Ok(hits)
        })
        .await
    }
}

fn map_fts_hit(row: &Row<'_>) -> rusqlite::Result<FtsSearchHit> {
    Ok(FtsSearchHit {
        local_rowid: row.get(0)?,
        server_msg_id: row.get(1)?,
        conversation_id: row.get(2)?,
        timeline_epoch: row.get(3)?,
        seq_id: row.get(4)?,
        sender_id: row.get(5)?,
        snippet_html: row.get(6)?,
        rank: row.get(7)?,
        created_at_ms: row.get(8)?,
    })
}

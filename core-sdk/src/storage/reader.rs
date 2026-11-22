//! Internal `SqliteReadOnlyPool` (`Semaphore` + `Mutex` + `spawn_blocking`, zero `r2d2`)
//! and query layer (`WP-04`, `ADR-002`, `BLK-G2-01`, `MED-G2-04`).

use std::fmt;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, Row, params};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::spawn_blocking;

use crate::storage::{
    ConversationMemberRow, ConversationRow, DbConnectionFactory, FtsSearchHit, MessageRow,
    OutboxItemRow, PageDirection, StorageError, SyncStateRow, TimelineCursor, fts_vi,
};

/// RAII guard returning a borrowed read-only `SQLite` connection to the pool before releasing its
/// semaphore permit.
struct PooledConnGuard {
    conn: Option<Connection>,
    pool: Arc<Mutex<Vec<Connection>>>,
    _permit: OwnedSemaphorePermit,
}

impl PooledConnGuard {
    fn conn(&self) -> Result<&Connection, StorageError> {
        self.conn
            .as_ref()
            .ok_or_else(|| StorageError::Pool("pooled connection missing".to_owned()))
    }
}

impl Drop for PooledConnGuard {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            match self.pool.lock() {
                Ok(mut guard) => guard.push(conn),
                Err(poisoned) => poisoned.into_inner().push(conn),
            }
        }
    }
}

/// Lightweight internal read-only `SQLite` connection pool (~60 lines of safe Rust; zero `r2d2`).
///
/// Opens 2–4 `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` connections via
/// [`DbConnectionFactory`] so UI queries and `FTS5` search run concurrently with the Single-Writer
/// OS thread without ever colliding on `links = "sqlite3"` or holding a `Mutex` across `.await`.
#[derive(Clone)]
pub struct SqliteReadOnlyPool {
    semaphore: Arc<Semaphore>,
    connections: Arc<Mutex<Vec<Connection>>>,
    pool_size: usize,
}

impl fmt::Debug for SqliteReadOnlyPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteReadOnlyPool")
            .field("pool_size", &self.pool_size)
            .field("available_permits", &self.semaphore.available_permits())
            .finish_non_exhaustive()
    }
}

impl SqliteReadOnlyPool {
    /// Opens `pool_size` read-only connections through `factory`.
    pub fn open(factory: &DbConnectionFactory, pool_size: usize) -> Result<Self, StorageError> {
        let count = pool_size.max(1);
        let mut conns = Vec::with_capacity(count);
        for _ in 0..count {
            conns.push(factory.open_reader()?);
        }
        Ok(Self {
            semaphore: Arc::new(Semaphore::new(count)),
            connections: Arc::new(Mutex::new(conns)),
            pool_size: count,
        })
    }

    /// Returns the fixed number of read-only connections managed by this pool.
    #[must_use]
    pub const fn pool_size(&self) -> usize {
        self.pool_size
    }

    /// Runs a synchronous read closure on a pooled read-only connection via `spawn_blocking`.
    pub async fn execute<T, F>(&self, op: F) -> Result<T, StorageError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, StorageError> + Send + 'static,
    {
        let permit = Arc::clone(&self.semaphore)
            .acquire_owned()
            .await
            .map_err(|_| StorageError::Pool("read-only pool semaphore closed".to_owned()))?;
        let pool = Arc::clone(&self.connections);

        spawn_blocking(move || {
            let conn = {
                let mut guard = pool
                    .lock()
                    .map_err(|_| StorageError::Pool("read-only pool mutex poisoned".to_owned()))?;
                guard.pop().ok_or_else(|| {
                    StorageError::Pool("read-only pool exhausted despite permit".to_owned())
                })?
            };
            let pooled = PooledConnGuard {
                conn: Some(conn),
                pool,
                _permit: permit,
            };
            op(pooled.conn()?)
        })
        .await
        .map_err(|err| StorageError::Pool(format!("blocking read task failed: {err}")))?
    }

    /// Reads a value from `local_meta`.
    pub async fn get_local_meta(
        &self,
        key: impl Into<String>,
    ) -> Result<Option<String>, StorageError> {
        let key = key.into();
        self.execute(move |conn| {
            let val = conn
                .query_row(
                    "SELECT value FROM local_meta WHERE key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(val)
        })
        .await
    }

    /// Lists conversations ordered by `idx_conversations_last_msg` (`last_message_at_ms DESC, id`).
    pub async fn list_conversations(
        &self,
        limit: u32,
        before_ms: Option<i64>,
    ) -> Result<Vec<ConversationRow>, StorageError> {
        self.execute(move |conn| {
            let mut rows = Vec::new();
            if let Some(before) = before_ms {
                let mut stmt = conn.prepare_cached(
                    "SELECT id, conv_type, title, avatar_media_id, my_role, current_epoch,
                            server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
                            last_message_preview, last_message_at_ms, updated_at_ms
                     FROM conversations
                     WHERE last_message_at_ms IS NOT NULL AND last_message_at_ms < ?1
                     ORDER BY last_message_at_ms DESC, id ASC
                     LIMIT ?2",
                )?;
                let iter = stmt.query_map(params![before, i64::from(limit)], map_conversation)?;
                for row in iter {
                    rows.push(row?);
                }
            } else {
                let mut stmt = conn.prepare_cached(
                    "SELECT id, conv_type, title, avatar_media_id, my_role, current_epoch,
                            server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
                            last_message_preview, last_message_at_ms, updated_at_ms
                     FROM conversations
                     ORDER BY last_message_at_ms DESC, id ASC
                     LIMIT ?1",
                )?;
                let iter = stmt.query_map(params![i64::from(limit)], map_conversation)?;
                for row in iter {
                    rows.push(row?);
                }
            }
            Ok(rows)
        })
        .await
    }

    /// Loads cached members of a conversation.
    pub async fn get_conversation_members(
        &self,
        conversation_id: impl Into<String>,
    ) -> Result<Vec<ConversationMemberRow>, StorageError> {
        let conv_id = conversation_id.into();
        self.execute(move |conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT conversation_id, user_id, role, joined_at_ms
                 FROM conversation_members_cache
                 WHERE conversation_id = ?1
                 ORDER BY joined_at_ms ASC, user_id ASC",
            )?;
            let mut out = Vec::new();
            let iter = stmt.query_map(params![conv_id], |row| {
                Ok(ConversationMemberRow {
                    conversation_id: row.get(0)?,
                    user_id: row.get(1)?,
                    role: row.get(2)?,
                    joined_at_ms: row.get(3)?,
                })
            })?;
            for item in iter {
                out.push(item?);
            }
            Ok(out)
        })
        .await
    }

    /// Reads the `sync_state` row for a single conversation.
    pub async fn get_sync_state(
        &self,
        conversation_id: impl Into<String>,
    ) -> Result<Option<SyncStateRow>, StorageError> {
        let conv_id = conversation_id.into();
        self.execute(move |conn| {
            let row = conn
                .query_row(
                    "SELECT conversation_id, timeline_epoch, local_last_seq,
                            gap_fill_from_seq, gap_fill_to_seq, sync_status, last_synced_at_ms
                     FROM sync_state
                     WHERE conversation_id = ?1",
                    params![conv_id],
                    map_sync_state,
                )
                .optional()?;
            Ok(row)
        })
        .await
    }

    /// Looks up a single message by `(conversation_id, server_msg_id)`.
    pub async fn get_message_by_server_id(
        &self,
        conversation_id: impl Into<String>,
        server_msg_id: impl Into<String>,
    ) -> Result<Option<MessageRow>, StorageError> {
        let conv_id = conversation_id.into();
        let msg_id = server_msg_id.into();
        self.execute(move |conn| {
            let row = conn
                .query_row(
                    "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                            timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                            body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                            edited_at_ms, revoked_at_ms, created_at_ms
                     FROM messages
                     WHERE conversation_id = ?1 AND server_msg_id = ?2",
                    params![conv_id, msg_id],
                    map_message,
                )
                .optional()?;
            Ok(row)
        })
        .await
    }

    /// Keyset-paginated timeline query backed by `idx_messages_timeline_page`.
    ///
    /// - When `cursor` is `None`, returns the latest `limit` committed messages (`DESC`).
    /// - When `cursor` is `Some(c)` and `direction` is `Older`, returns messages strictly older
    ///   than `c` (`DESC`).
    /// - When `cursor` is `Some(c)` and `direction` is `Newer`, returns messages strictly newer
    ///   than `c` (`ASC`).
    pub async fn get_messages_page(
        &self,
        conversation_id: impl Into<String>,
        cursor: Option<TimelineCursor>,
        direction: PageDirection,
        limit: u32,
    ) -> Result<Vec<MessageRow>, StorageError> {
        let conv_id = conversation_id.into();
        self.execute(move |conn| {
            let mut rows = Vec::new();
            let lim = i64::from(limit);
            match (cursor, direction) {
                (None, _) => {
                    let mut stmt = conn.prepare_cached(
                        "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                                timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                                body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                                edited_at_ms, revoked_at_ms, created_at_ms
                         FROM messages
                         WHERE conversation_id = ?1 AND seq_id IS NOT NULL
                         ORDER BY timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC
                         LIMIT ?2",
                    )?;
                    let iter = stmt.query_map(params![conv_id, lim], map_message)?;
                    for row in iter {
                        rows.push(row?);
                    }
                }
                (Some(cur), PageDirection::Older) => {
                    let mut stmt = conn.prepare_cached(
                        "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                                timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                                body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                                edited_at_ms, revoked_at_ms, created_at_ms
                         FROM messages
                         WHERE conversation_id = ?1
                           AND seq_id IS NOT NULL
                           AND (timeline_epoch, seq_id, seq_sub_order, local_rowid) < (?2, ?3, ?4, ?5)
                         ORDER BY timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC
                         LIMIT ?6",
                    )?;
                    let iter = stmt.query_map(
                        params![
                            conv_id,
                            cur.timeline_epoch,
                            cur.seq_id,
                            cur.seq_sub_order,
                            cur.local_rowid,
                            lim
                        ],
                        map_message,
                    )?;
                    for row in iter {
                        rows.push(row?);
                    }
                }
                (Some(cur), PageDirection::Newer) => {
                    let mut stmt = conn.prepare_cached(
                        "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                                timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                                body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                                edited_at_ms, revoked_at_ms, created_at_ms
                         FROM messages
                         WHERE conversation_id = ?1
                           AND seq_id IS NOT NULL
                           AND (timeline_epoch, seq_id, seq_sub_order, local_rowid) > (?2, ?3, ?4, ?5)
                         ORDER BY timeline_epoch ASC, seq_id ASC, seq_sub_order ASC, local_rowid ASC
                         LIMIT ?6",
                    )?;
                    let iter = stmt.query_map(
                        params![
                            conv_id,
                            cur.timeline_epoch,
                            cur.seq_id,
                            cur.seq_sub_order,
                            cur.local_rowid,
                            lim
                        ],
                        map_message,
                    )?;
                    for row in iter {
                        rows.push(row?);
                    }
                }
            }
            Ok(rows)
        })
        .await
    }

    /// Loads a bounded window of messages centered around `target_rowid` (Jump-to-Context from
    /// `FTS5` search hits without loading 100k messages into RAM, `US-015` AC#3).
    ///
    /// Returned messages are ordered chronologically ascending (`older .. target .. newer`).
    pub async fn jump_to_context(
        &self,
        conversation_id: impl Into<String>,
        target_rowid: i64,
        half_window: u32,
    ) -> Result<Vec<MessageRow>, StorageError> {
        let conv_id = conversation_id.into();
        self.execute(move |conn| {
            let Some(anchor) = conn
                .query_row(
                    "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                            timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                            body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                            edited_at_ms, revoked_at_ms, created_at_ms
                     FROM messages
                     WHERE conversation_id = ?1 AND local_rowid = ?2",
                    params![conv_id, target_rowid],
                    map_message,
                )
                .optional()?
            else {
                return Ok(Vec::new());
            };

            let Some(cur) = anchor.cursor() else {
                return Ok(vec![anchor]);
            };

            let window = i64::from(half_window);
            let mut older = Vec::new();
            {
                let mut stmt = conn.prepare_cached(
                    "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                            timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                            body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                            edited_at_ms, revoked_at_ms, created_at_ms
                     FROM messages
                     WHERE conversation_id = ?1
                       AND seq_id IS NOT NULL
                       AND (timeline_epoch, seq_id, seq_sub_order, local_rowid) < (?2, ?3, ?4, ?5)
                     ORDER BY timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC
                     LIMIT ?6",
                )?;
                let iter = stmt.query_map(
                    params![
                        conv_id,
                        cur.timeline_epoch,
                        cur.seq_id,
                        cur.seq_sub_order,
                        cur.local_rowid,
                        window
                    ],
                    map_message,
                )?;
                for row in iter {
                    older.push(row?);
                }
            }
            older.reverse();

            let mut newer = Vec::new();
            {
                let mut stmt = conn.prepare_cached(
                    "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                            timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                            body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                            edited_at_ms, revoked_at_ms, created_at_ms
                     FROM messages
                     WHERE conversation_id = ?1
                       AND seq_id IS NOT NULL
                       AND (timeline_epoch, seq_id, seq_sub_order, local_rowid) > (?2, ?3, ?4, ?5)
                     ORDER BY timeline_epoch ASC, seq_id ASC, seq_sub_order ASC, local_rowid ASC
                     LIMIT ?6",
                )?;
                let iter = stmt.query_map(
                    params![
                        conv_id,
                        cur.timeline_epoch,
                        cur.seq_id,
                        cur.seq_sub_order,
                        cur.local_rowid,
                        window
                    ],
                    map_message,
                )?;
                for row in iter {
                    newer.push(row?);
                }
            }

            let mut combined = Vec::with_capacity(older.len() + 1 + newer.len());
            combined.extend(older);
            combined.push(anchor);
            combined.extend(newer);
            Ok(combined)
        })
        .await
    }

    /// Queries optimistic/pending messages (`seq_id IS NULL`) using `idx_messages_pending_outbox`.
    pub async fn get_pending_messages(
        &self,
        conversation_id: impl Into<String>,
    ) -> Result<Vec<MessageRow>, StorageError> {
        let conv_id = conversation_id.into();
        self.execute(move |conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                        timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                        body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                        edited_at_ms, revoked_at_ms, created_at_ms
                 FROM messages
                 WHERE conversation_id = ?1 AND seq_id IS NULL
                 ORDER BY created_at_ms ASC, local_rowid ASC",
            )?;
            let mut rows = Vec::new();
            let iter = stmt.query_map(params![conv_id], map_message)?;
            for row in iter {
                rows.push(row?);
            }
            Ok(rows)
        })
        .await
    }

    /// Queries due `PENDING` outbox entries using `idx_outbox_queue_ready` (automatically skipping
    /// `FAILED_PERMANENT` rows per `US-016` AC#4).
    pub async fn get_ready_outbox_items(
        &self,
        now_ms: i64,
        limit: u32,
    ) -> Result<Vec<OutboxItemRow>, StorageError> {
        self.execute(move |conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, client_msg_id, conversation_id, payload_type, payload_blob,
                        local_file_path, status, attempt_count, next_retry_at_ms,
                        last_error_code, created_at_ms
                 FROM outbox_queue
                 WHERE status = 'PENDING' AND next_retry_at_ms <= ?1
                 ORDER BY next_retry_at_ms ASC, id ASC
                 LIMIT ?2",
            )?;
            let mut rows = Vec::new();
            let iter = stmt.query_map(params![now_ms, i64::from(limit)], map_outbox_item)?;
            for row in iter {
                rows.push(row?);
            }
            Ok(rows)
        })
        .await
    }

    /// Full-text search powered by `fts_messages` + `vi_norm` tokenizer (`US-015`, `MED-G2-04`).
    ///
    /// Calls [`fts_vi::sanitize_fts5_query`]: if no valid tokens remain (`None`), returns
    /// `Ok(vec![])` immediately in Rust without touching `SQLite`.
    pub async fn search_messages_fts(
        &self,
        query: &str,
        conversation_id: Option<String>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<FtsSearchHit>, StorageError> {
        let Some(sanitized) = fts_vi::sanitize_fts5_query(query) else {
            return Ok(Vec::new());
        };

        self.execute(move |conn| {
            let mut hits = Vec::new();
            let lim = i64::from(limit);
            let off = i64::from(offset);

            if let Some(conv_id) = conversation_id {
                let mut stmt = conn.prepare_cached(
                    "SELECT m.local_rowid,
                            m.server_msg_id,
                            m.conversation_id,
                            m.timeline_epoch,
                            m.seq_id,
                            m.sender_id,
                            snippet(fts_messages, 0, '<b>', '</b>', '…', 12) AS snippet_html,
                            bm25(fts_messages) AS rank,
                            m.created_at_ms
                     FROM fts_messages
                     JOIN messages m ON m.local_rowid = fts_messages.rowid
                     WHERE fts_messages MATCH ?1
                       AND m.conversation_id = ?2
                       AND m.revoked_at_ms IS NULL
                     ORDER BY rank ASC, m.created_at_ms DESC
                     LIMIT ?3 OFFSET ?4",
                )?;
                let iter = stmt.query_map(params![sanitized, conv_id, lim, off], map_fts_hit)?;
                for hit in iter {
                    hits.push(hit?);
                }
            } else {
                let mut stmt = conn.prepare_cached(
                    "SELECT m.local_rowid,
                            m.server_msg_id,
                            m.conversation_id,
                            m.timeline_epoch,
                            m.seq_id,
                            m.sender_id,
                            snippet(fts_messages, 0, '<b>', '</b>', '…', 12) AS snippet_html,
                            bm25(fts_messages) AS rank,
                            m.created_at_ms
                     FROM fts_messages
                     JOIN messages m ON m.local_rowid = fts_messages.rowid
                     WHERE fts_messages MATCH ?1
                       AND m.revoked_at_ms IS NULL
                     ORDER BY rank ASC, m.created_at_ms DESC
                     LIMIT ?2 OFFSET ?3",
                )?;
                let iter = stmt.query_map(params![sanitized, lim, off], map_fts_hit)?;
                for hit in iter {
                    hits.push(hit?);
                }
            }

            Ok(hits)
        })
        .await
    }
}

fn map_conversation(row: &Row<'_>) -> rusqlite::Result<ConversationRow> {
    Ok(ConversationRow {
        id: row.get(0)?,
        conv_type: row.get(1)?,
        title: row.get(2)?,
        avatar_media_id: row.get(3)?,
        my_role: row.get(4)?,
        current_epoch: row.get(5)?,
        server_head_seq: row.get(6)?,
        last_read_seq_id: row.get(7)?,
        unread_count: row.get(8)?,
        muted_until_ms: row.get(9)?,
        last_message_preview: row.get(10)?,
        last_message_at_ms: row.get(11)?,
        updated_at_ms: row.get(12)?,
    })
}

fn map_sync_state(row: &Row<'_>) -> rusqlite::Result<SyncStateRow> {
    Ok(SyncStateRow {
        conversation_id: row.get(0)?,
        timeline_epoch: row.get(1)?,
        local_last_seq: row.get(2)?,
        gap_fill_from_seq: row.get(3)?,
        gap_fill_to_seq: row.get(4)?,
        sync_status: row.get(5)?,
        last_synced_at_ms: row.get(6)?,
    })
}

fn map_message(row: &Row<'_>) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        local_rowid: row.get(0)?,
        server_msg_id: row.get(1)?,
        client_msg_id: row.get(2)?,
        conversation_id: row.get(3)?,
        timeline_epoch: row.get(4)?,
        seq_id: row.get(5)?,
        seq_sub_order: row.get(6)?,
        sender_id: row.get(7)?,
        msg_type: row.get(8)?,
        body_text: row.get(9)?,
        media_id: row.get(10)?,
        reply_to_msg_id: row.get(11)?,
        metadata_json: row.get(12)?,
        send_status: row.get(13)?,
        edited_at_ms: row.get(14)?,
        revoked_at_ms: row.get(15)?,
        created_at_ms: row.get(16)?,
    })
}

fn map_outbox_item(row: &Row<'_>) -> rusqlite::Result<OutboxItemRow> {
    Ok(OutboxItemRow {
        id: row.get(0)?,
        client_msg_id: row.get(1)?,
        conversation_id: row.get(2)?,
        payload_type: row.get(3)?,
        payload_blob: row.get(4)?,
        local_file_path: row.get(5)?,
        status: row.get(6)?,
        attempt_count: row.get(7)?,
        next_retry_at_ms: row.get(8)?,
        last_error_code: row.get(9)?,
        created_at_ms: row.get(10)?,
    })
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use tempfile::tempdir;
    use tokio::task::JoinSet;

    use crate::storage::{
        ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, NewMessageRecord,
        NewOutboxItem, PageDirection, StorageError,
    };

    fn sample_conversation(id: &str) -> ConversationRow {
        ConversationRow {
            id: id.to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Phòng thử nghiệm".to_owned()),
            avatar_media_id: None,
            my_role: "OWNER".to_owned(),
            current_epoch: 1,
            server_head_seq: 0,
            last_read_seq_id: 0,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: Some(1_000),
            updated_at_ms: 1_000,
        }
    }

    fn sample_message(conv_id: &str, seq: i64, body: &str) -> NewMessageRecord {
        NewMessageRecord {
            server_msg_id: Some(format!("srv-{conv_id}-{seq}")),
            client_msg_id: format!("cli-{conv_id}-{seq}"),
            conversation_id: conv_id.to_owned(),
            timeline_epoch: 1,
            seq_id: Some(seq),
            seq_sub_order: 0,
            sender_id: "user-1".to_owned(),
            msg_type: "TEXT".to_owned(),
            body_text: Some(body.to_owned()),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: 1_000 + seq,
        }
    }

    async fn run_concurrent_reader_loop(
        reader: crate::storage::SqliteReadOnlyPool,
        worker_idx: usize,
        done_flag: Arc<AtomicBool>,
        busy_counter: Arc<AtomicUsize>,
        other_counter: Arc<AtomicUsize>,
        read_counter: Arc<AtomicUsize>,
    ) {
        let query = if worker_idx.is_multiple_of(2) {
            "dong bo"
        } else {
            "dong ho"
        };
        while !done_flag.load(Ordering::Acquire) {
            let page_res = reader
                .get_messages_page("conv-stress", None, PageDirection::Older, 30)
                .await;
            let fts_res = reader
                .search_messages_fts(query, Some("conv-stress".to_owned()), 20, 0)
                .await;

            for res in [page_res.map(|_| ()), fts_res.map(|_| ())] {
                match res {
                    Ok(()) => {
                        read_counter.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(StorageError::Sqlite(sql_err))
                        if matches!(
                            sql_err.sqlite_error_code(),
                            Some(
                                rusqlite::ErrorCode::DatabaseBusy
                                    | rusqlite::ErrorCode::DatabaseLocked
                            )
                        ) =>
                    {
                        busy_counter.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        other_counter.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn stress_5000_batched_writes_with_4_concurrent_readers_zero_sqlite_busy() {
        // Arrange
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("stress_chat_core.db");
        let factory = DbConnectionFactory::new(
            DbConfig::new(&db_path, DeviceMemoryProfile::Desktop).with_reader_pool_size(4),
        );
        let storage = factory.open_storage().expect("open local storage");
        storage
            .writer()
            .upsert_conversation(sample_conversation("conv-stress"))
            .await
            .expect("insert conversation");

        let done_writing = Arc::new(AtomicBool::new(false));
        let busy_errors = Arc::new(AtomicUsize::new(0));
        let other_errors = Arc::new(AtomicUsize::new(0));
        let total_reads = Arc::new(AtomicUsize::new(0));

        // Act: spawn 4 concurrent reader tasks running pagination + FTS5 continuously
        let mut readers = JoinSet::new();
        for worker_idx in 0..4_usize {
            readers.spawn(run_concurrent_reader_loop(
                storage.reader().clone(),
                worker_idx,
                Arc::clone(&done_writing),
                Arc::clone(&busy_errors),
                Arc::clone(&other_errors),
                Arc::clone(&total_reads),
            ));
        }

        // Act: batch-write 5,000 messages in chunks of 500 via Single-Writer OS thread
        let mut batch = Vec::with_capacity(5_000);
        for seq in 1..=5_000_i64 {
            let body = if seq % 10 == 0 {
                format!("đồng bộ dữ liệu ĐỒNG HỒ số {seq}")
            } else {
                format!("Tin nhắn thông thường số {seq}")
            };
            batch.push(sample_message("conv-stress", seq, &body));
        }

        let written = storage
            .writer()
            .upsert_messages_batch(batch)
            .await
            .expect("batch write 5000 messages must not fail");
        done_writing.store(true, Ordering::Release);

        while let Some(joined) = readers.join_next().await {
            joined.expect("reader task must not panic");
        }

        let final_hits = storage
            .reader()
            .search_messages_fts("dong ho", Some("conv-stress".to_owned()), 600, 0)
            .await
            .expect("final fts search");
        let maint = storage
            .writer()
            .run_idle_maintenance(200)
            .await
            .expect("idle maintenance");
        storage.writer().shutdown().await.expect("writer shutdown");

        // Assert
        assert_eq!(written, 5_000);
        assert_eq!(busy_errors.load(Ordering::Acquire), 0);
        assert_eq!(other_errors.load(Ordering::Acquire), 0);
        assert!(total_reads.load(Ordering::Acquire) > 0);
        assert_eq!(final_hits.len(), 500);
        assert_eq!(maint.vacuum_pages_requested, 200);
    }

    #[tokio::test]
    async fn search_messages_fts_early_returns_empty_on_punctuation_and_hides_revoked() {
        // Arrange
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("fts_end_to_end.db");
        let storage =
            DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Mobile))
                .open_storage()
                .expect("open storage");

        storage
            .writer()
            .upsert_conversation(sample_conversation("c1"))
            .await
            .expect("insert conv");
        storage
            .writer()
            .insert_message(sample_message("c1", 1, "đồng bộ dữ liệu ĐỒNG HỒ"))
            .await
            .expect("insert msg");

        // Act
        let punct_hits = storage
            .reader()
            .search_messages_fts("*** --- ???", None, 20, 0)
            .await
            .expect("punctuation-only query must return Ok(vec![])");
        let sync_term_hits = storage
            .reader()
            .search_messages_fts("dong bo", Some("c1".to_owned()), 20, 0)
            .await
            .expect("dong bo search");
        let clock_term_hits = storage
            .reader()
            .search_messages_fts("dong ho", Some("c1".to_owned()), 20, 0)
            .await
            .expect("dong ho search");

        let revoked = storage
            .writer()
            .revoke_message("c1", "srv-c1-1", 9_999)
            .await
            .expect("revoke msg");
        let after_revoke_hits = storage
            .reader()
            .search_messages_fts("dong bo", Some("c1".to_owned()), 20, 0)
            .await
            .expect("search after revoke");

        storage.writer().shutdown().await.expect("shutdown");

        // Assert
        assert!(punct_hits.is_empty());
        assert_eq!(sync_term_hits.len(), 1);
        assert_eq!(clock_term_hits.len(), 1);
        assert!(clock_term_hits[0].snippet_html.contains("<b>ĐỒNG</b>"));
        assert!(revoked);
        assert!(after_revoke_hits.is_empty());
    }

    #[tokio::test]
    async fn pagination_jump_to_context_and_outbox_queries_work_accurately() {
        // Arrange
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("paging.db");
        let storage =
            DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop))
                .open_storage()
                .expect("open storage");
        storage
            .writer()
            .upsert_conversation(sample_conversation("c1"))
            .await
            .expect("conv");

        let msgs: Vec<NewMessageRecord> = (1..=25_i64)
            .map(|seq| sample_message("c1", seq, &format!("msg {seq}")))
            .collect();
        storage
            .writer()
            .upsert_messages_batch(msgs)
            .await
            .expect("insert 25 msgs");

        // Insert a pending optimistic message (seq_id = NULL) and an outbox item
        let mut pending = sample_message("c1", 99, "pending text");
        pending.server_msg_id = None;
        pending.seq_id = None;
        pending.client_msg_id = "pending-1".to_owned();
        pending.send_status = "SENDING".to_owned();
        storage
            .writer()
            .insert_message(pending)
            .await
            .expect("insert pending");
        storage
            .writer()
            .enqueue_outbox(NewOutboxItem {
                client_msg_id: "pending-1".to_owned(),
                conversation_id: "c1".to_owned(),
                payload_type: "SEND_TEXT".to_owned(),
                payload_blob: vec![1, 2, 3],
                local_file_path: None,
                next_retry_at_ms: 500,
                created_at_ms: 500,
            })
            .await
            .expect("enqueue outbox");

        // Act
        let page1 = storage
            .reader()
            .get_messages_page("c1", None, PageDirection::Older, 10)
            .await
            .expect("page 1");
        let cursor = page1
            .last()
            .and_then(crate::storage::MessageRow::cursor)
            .expect("cursor");
        let page2 = storage
            .reader()
            .get_messages_page("c1", Some(cursor), PageDirection::Older, 10)
            .await
            .expect("page 2");
        let target = storage
            .reader()
            .get_message_by_server_id("c1", "srv-c1-12")
            .await
            .expect("find target")
            .expect("target exists");
        let context = storage
            .reader()
            .jump_to_context("c1", target.local_rowid, 3)
            .await
            .expect("jump to context");
        let pending_rows = storage
            .reader()
            .get_pending_messages("c1")
            .await
            .expect("pending messages");
        let ready_outbox = storage
            .reader()
            .get_ready_outbox_items(1_000, 10)
            .await
            .expect("ready outbox");

        // Assert
        assert_eq!(page1.len(), 10);
        assert_eq!(page1[0].seq_id, Some(25));
        assert_eq!(page1[9].seq_id, Some(16));
        assert_eq!(page2.len(), 10);
        assert_eq!(page2[0].seq_id, Some(15));
        assert_eq!(page2[9].seq_id, Some(6));
        assert_eq!(context.len(), 7);
        assert_eq!(context[0].seq_id, Some(9));
        assert_eq!(context[3].seq_id, Some(12));
        assert_eq!(context[6].seq_id, Some(15));
        assert_eq!(pending_rows.len(), 1);
        assert_eq!(pending_rows[0].client_msg_id, "pending-1");
        assert_eq!(ready_outbox.len(), 1);
        assert_eq!(ready_outbox[0].client_msg_id, "pending-1");

        storage.writer().shutdown().await.expect("shutdown");
    }
}

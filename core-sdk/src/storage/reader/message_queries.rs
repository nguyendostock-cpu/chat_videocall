//! Read-only timeline message pagination, jump-to-context, and outbox queries on
//! [`SqliteReadOnlyPool`].

use rusqlite::{Connection, OptionalExtension, params};

use crate::storage::{MessageRow, OutboxItemRow, PageDirection, StorageError, TimelineCursor};

use super::SqliteReadOnlyPool;
use super::mappers::{map_message, map_outbox_item};

const SQL_GET_MESSAGE_BY_SERVER_ID: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1 AND server_msg_id = ?2
";

const SQL_GET_MESSAGE_BY_CLIENT_ID: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1 AND client_msg_id = ?2
";

const SQL_GET_MESSAGE_BY_ROWID: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1 AND local_rowid = ?2
";

const SQL_GET_MESSAGES_LATEST: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1 AND seq_id IS NOT NULL
ORDER BY timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC
LIMIT ?2
";

const SQL_GET_MESSAGES_OLDER: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1
  AND seq_id IS NOT NULL
  AND (timeline_epoch, seq_id, seq_sub_order, local_rowid) < (?2, ?3, ?4, ?5)
ORDER BY timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC
LIMIT ?6
";

const SQL_GET_MESSAGES_NEWER: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1
  AND seq_id IS NOT NULL
  AND (timeline_epoch, seq_id, seq_sub_order, local_rowid) > (?2, ?3, ?4, ?5)
ORDER BY timeline_epoch ASC, seq_id ASC, seq_sub_order ASC, local_rowid ASC
LIMIT ?6
";

const SQL_GET_PENDING_MESSAGES: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1 AND seq_id IS NULL
ORDER BY created_at_ms ASC, local_rowid ASC
";

const SQL_GET_READY_OUTBOX: &str = r"
SELECT id, client_msg_id, conversation_id, payload_type, payload_blob,
       local_file_path, status, attempt_count, next_retry_at_ms,
       last_error_code, created_at_ms
FROM outbox_queue
WHERE status = 'PENDING' AND next_retry_at_ms <= ?1
ORDER BY next_retry_at_ms ASC, id ASC
LIMIT ?2
";

impl SqliteReadOnlyPool {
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
                    SQL_GET_MESSAGE_BY_SERVER_ID,
                    params![conv_id, msg_id],
                    map_message,
                )
                .optional()?;
            Ok(row)
        })
        .await
    }

    /// Looks up a single message by `(conversation_id, client_msg_id)`.
    pub async fn get_message_by_client_id(
        &self,
        conversation_id: impl Into<String>,
        client_msg_id: impl Into<String>,
    ) -> Result<Option<MessageRow>, StorageError> {
        let conv_id = conversation_id.into();
        let msg_id = client_msg_id.into();
        self.execute(move |conn| {
            let row = conn
                .query_row(
                    SQL_GET_MESSAGE_BY_CLIENT_ID,
                    params![conv_id, msg_id],
                    map_message,
                )
                .optional()?;
            Ok(row)
        })
        .await
    }

    /// Keyset-paginated timeline query backed by `idx_messages_timeline_page`.
    pub async fn get_messages_page(
        &self,
        conversation_id: impl Into<String>,
        cursor: Option<TimelineCursor>,
        direction: PageDirection,
        limit: u32,
    ) -> Result<Vec<MessageRow>, StorageError> {
        let conv_id = conversation_id.into();
        self.execute(move |conn| {
            let lim = i64::from(limit);
            match (cursor, direction) {
                (None, _) => query_messages_latest(conn, &conv_id, lim),
                (Some(cur), PageDirection::Older) => {
                    query_messages_cursor(conn, SQL_GET_MESSAGES_OLDER, &conv_id, cur, lim)
                }
                (Some(cur), PageDirection::Newer) => {
                    query_messages_cursor(conn, SQL_GET_MESSAGES_NEWER, &conv_id, cur, lim)
                }
            }
        })
        .await
    }

    /// Loads a bounded window of messages centered around `target_rowid` (Jump-to-Context from
    /// `FTS5` search hits without loading 100k messages into RAM, `US-015` AC#3).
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
                    SQL_GET_MESSAGE_BY_ROWID,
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
            let mut older =
                query_messages_cursor(conn, SQL_GET_MESSAGES_OLDER, &conv_id, cur, window)?;
            older.reverse();
            let newer = query_messages_cursor(conn, SQL_GET_MESSAGES_NEWER, &conv_id, cur, window)?;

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
            let mut stmt = conn.prepare_cached(SQL_GET_PENDING_MESSAGES)?;
            let mut rows = Vec::new();
            for row in stmt.query_map(params![conv_id], map_message)? {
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
            let mut stmt = conn.prepare_cached(SQL_GET_READY_OUTBOX)?;
            let mut rows = Vec::new();
            for row in stmt.query_map(params![now_ms, i64::from(limit)], map_outbox_item)? {
                rows.push(row?);
            }
            Ok(rows)
        })
        .await
    }
}

fn query_messages_latest(
    conn: &Connection,
    conv_id: &str,
    limit: i64,
) -> Result<Vec<MessageRow>, StorageError> {
    let mut stmt = conn.prepare_cached(SQL_GET_MESSAGES_LATEST)?;
    let mut rows = Vec::new();
    for row in stmt.query_map(params![conv_id, limit], map_message)? {
        rows.push(row?);
    }
    Ok(rows)
}

fn query_messages_cursor(
    conn: &Connection,
    sql: &str,
    conv_id: &str,
    cur: TimelineCursor,
    limit: i64,
) -> Result<Vec<MessageRow>, StorageError> {
    let mut stmt = conn.prepare_cached(sql)?;
    let mut rows = Vec::new();
    let iter = stmt.query_map(
        params![
            conv_id,
            cur.timeline_epoch,
            cur.seq_id,
            cur.seq_sub_order,
            cur.local_rowid,
            limit
        ],
        map_message,
    )?;
    for row in iter {
        rows.push(row?);
    }
    Ok(rows)
}

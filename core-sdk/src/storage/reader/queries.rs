//! Read-only timeline, conversation, sync-state, and outbox queries on [`SqliteReadOnlyPool`].

use rusqlite::{Connection, OptionalExtension, params};

use crate::storage::{
    ConversationMemberRow, ConversationRow, MessageRow, OutboxItemRow, PageDirection, StorageError,
    SyncStateRow, TimelineCursor, UserCacheRecord,
};

use super::SqliteReadOnlyPool;
use super::mappers::{
    map_conversation, map_message, map_outbox_item, map_sync_state, map_user_cache,
};

const SQL_GET_LOCAL_META: &str = "SELECT value FROM local_meta WHERE key = ?1";

const SQL_GET_USER_CACHE: &str = r"
SELECT id, username, display_name, avatar_media_id, is_blocked, updated_at_ms
FROM users_cache
WHERE id = ?1
";

const SQL_LIST_CONVERSATIONS_BEFORE: &str = r"
SELECT id, conv_type, title, avatar_media_id, my_role, current_epoch,
       server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
       last_message_preview, last_message_at_ms, updated_at_ms
FROM conversations
WHERE last_message_at_ms IS NOT NULL AND last_message_at_ms < ?1
ORDER BY last_message_at_ms DESC, id ASC
LIMIT ?2
";

const SQL_LIST_CONVERSATIONS: &str = r"
SELECT id, conv_type, title, avatar_media_id, my_role, current_epoch,
       server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
       last_message_preview, last_message_at_ms, updated_at_ms
FROM conversations
ORDER BY last_message_at_ms DESC, id ASC
LIMIT ?1
";

const SQL_GET_CONVERSATION_MEMBERS: &str = r"
SELECT conversation_id, user_id, role, joined_at_ms
FROM conversation_members_cache
WHERE conversation_id = ?1
ORDER BY joined_at_ms ASC, user_id ASC
";

const SQL_GET_SYNC_STATE: &str = r"
SELECT conversation_id, timeline_epoch, local_last_seq,
       gap_fill_from_seq, gap_fill_to_seq, sync_status, last_synced_at_ms
FROM sync_state
WHERE conversation_id = ?1
";

const SQL_GET_MESSAGE_BY_SERVER_ID: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1 AND server_msg_id = ?2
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
    /// Reads a value from `local_meta`.
    pub async fn get_local_meta(
        &self,
        key: impl Into<String>,
    ) -> Result<Option<String>, StorageError> {
        let key = key.into();
        self.execute(move |conn| {
            let val = conn
                .query_row(SQL_GET_LOCAL_META, params![key], |row| row.get(0))
                .optional()?;
            Ok(val)
        })
        .await
    }

    /// Looks up a cached user profile from `users_cache` by `user_id`.
    pub async fn get_user_cache(
        &self,
        user_id: impl Into<String>,
    ) -> Result<Option<UserCacheRecord>, StorageError> {
        let uid = user_id.into();
        self.execute(move |conn| {
            let row = conn
                .query_row(SQL_GET_USER_CACHE, params![uid], map_user_cache)
                .optional()?;
            Ok(row)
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
                let mut stmt = conn.prepare_cached(SQL_LIST_CONVERSATIONS_BEFORE)?;
                for row in stmt.query_map(params![before, i64::from(limit)], map_conversation)? {
                    rows.push(row?);
                }
            } else {
                let mut stmt = conn.prepare_cached(SQL_LIST_CONVERSATIONS)?;
                for row in stmt.query_map(params![i64::from(limit)], map_conversation)? {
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
            let mut stmt = conn.prepare_cached(SQL_GET_CONVERSATION_MEMBERS)?;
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
                .query_row(SQL_GET_SYNC_STATE, params![conv_id], map_sync_state)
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
                    SQL_GET_MESSAGE_BY_SERVER_ID,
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

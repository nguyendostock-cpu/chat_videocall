//! Read-only metadata, user cache, conversation, and sync-state queries on
//! [`SqliteReadOnlyPool`].

use rusqlite::{OptionalExtension, params};

use crate::storage::{
    ConversationMemberRow, ConversationRow, MediaCacheRow, StorageError, SyncStateRow,
    UserCacheRecord,
};

use super::SqliteReadOnlyPool;
use super::mappers::{map_conversation, map_media_cache, map_sync_state, map_user_cache};

const SQL_GET_LOCAL_META: &str = "SELECT value FROM local_meta WHERE key = ?1";

const SQL_GET_USER_CACHE: &str = r"
SELECT id, username, display_name, avatar_media_id, is_blocked, updated_at_ms
FROM users_cache
WHERE id = ?1
";

const SQL_GET_CONVERSATION: &str = r"
SELECT id, conv_type, title, avatar_media_id, my_role, current_epoch,
       server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
       last_message_preview, last_message_at_ms, updated_at_ms
FROM conversations
WHERE id = ?1
";

const SQL_HAS_UNTITLED_CONVERSATIONS: &str =
    "SELECT EXISTS(SELECT 1 FROM conversations WHERE title IS NULL OR TRIM(title) = '')";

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

const SQL_LIST_LRU_READY_MEDIA: &str = r"
SELECT media_id, conversation_id, file_name, mime_type, size_bytes,
       width, height, local_path, thumbnail_path, download_status,
       last_accessed_at_ms, media_kind, usage_scope, origin_kind,
       expires_at_ms, sha256_hex, is_encrypted, pinned
FROM media_cache
WHERE download_status = 'READY'
ORDER BY last_accessed_at_ms ASC, media_id ASC
LIMIT ?1
";

const SQL_GET_MEDIA_CACHE_BY_ID: &str = r"
SELECT media_id, conversation_id, file_name, mime_type, size_bytes,
       width, height, local_path, thumbnail_path, download_status,
       last_accessed_at_ms, media_kind, usage_scope, origin_kind,
       expires_at_ms, sha256_hex, is_encrypted, pinned
FROM media_cache
WHERE media_id = ?1
";

const SQL_LIST_ALL_MEDIA_CACHE: &str = r"
SELECT media_id, conversation_id, file_name, mime_type, size_bytes,
       width, height, local_path, thumbnail_path, download_status,
       last_accessed_at_ms, media_kind, usage_scope, origin_kind,
       expires_at_ms, sha256_hex, is_encrypted, pinned
FROM media_cache
ORDER BY last_accessed_at_ms ASC, media_id ASC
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

    /// Looks up a single conversation row by ID from `conversations`.
    pub async fn get_conversation(
        &self,
        conversation_id: impl Into<String>,
    ) -> Result<Option<ConversationRow>, StorageError> {
        let conv_id = conversation_id.into();
        self.execute(move |conn| {
            let row = conn
                .query_row(SQL_GET_CONVERSATION, params![conv_id], map_conversation)
                .optional()?;
            Ok(row)
        })
        .await
    }

    /// Returns `true` when at least one local conversation is missing a display title.
    pub async fn has_untitled_conversations(&self) -> Result<bool, StorageError> {
        self.execute(move |conn| {
            let exists: i64 =
                conn.query_row(SQL_HAS_UNTITLED_CONVERSATIONS, [], |row| row.get(0))?;
            Ok(exists != 0)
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

    /// Lists `READY` entries from `media_cache` in LRU order (`idx_media_cache_lru`) for low-disk
    /// eviction (`US-031` AC#3).
    pub async fn list_lru_ready_media(
        &self,
        limit: u32,
    ) -> Result<Vec<MediaCacheRow>, StorageError> {
        self.execute(move |conn| {
            let mut stmt = conn.prepare_cached(SQL_LIST_LRU_READY_MEDIA)?;
            let mut out = Vec::new();
            for item in stmt.query_map(params![i64::from(limit)], map_media_cache)? {
                out.push(item?);
            }
            Ok(out)
        })
        .await
    }

    /// Looks up a single `media_cache` entry by `media_id`.
    pub async fn get_media_cache_by_id(
        &self,
        media_id: impl Into<String>,
    ) -> Result<Option<MediaCacheRow>, StorageError> {
        let mid = media_id.into();
        self.execute(move |conn| {
            let row = conn
                .query_row(SQL_GET_MEDIA_CACHE_BY_ID, params![mid], map_media_cache)
                .optional()?;
            Ok(row)
        })
        .await
    }

    /// Lists all `media_cache` rows ordered by `last_accessed_at_ms ASC` for storage inspection & cleanup.
    pub async fn list_all_media_cache(&self) -> Result<Vec<MediaCacheRow>, StorageError> {
        self.execute(move |conn| {
            let mut stmt = conn.prepare_cached(SQL_LIST_ALL_MEDIA_CACHE)?;
            let mut out = Vec::new();
            for item in stmt.query_map([], map_media_cache)? {
                out.push(item?);
            }
            Ok(out)
        })
        .await
    }
}

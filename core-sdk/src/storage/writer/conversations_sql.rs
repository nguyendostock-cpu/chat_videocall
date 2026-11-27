//! `SQLite` write operations for metadata, users, conversations, members, sync state & media cache.

use rusqlite::{Connection, TransactionBehavior, params};

use crate::storage::{
    ConversationMemberRow, ConversationRow, MediaCacheRow, StorageError, SyncStateRow,
    UserCacheRecord,
};

const SQL_SET_LOCAL_META: &str = r"
INSERT INTO local_meta (key, value) VALUES (?1, ?2)
ON CONFLICT(key) DO UPDATE SET value = excluded.value
";

const SQL_DELETE_LOCAL_META: &str = "DELETE FROM local_meta WHERE key = ?1";

const SQL_UPSERT_USER_CACHE: &str = r"
INSERT INTO users_cache (id, username, display_name, avatar_media_id, is_blocked, updated_at_ms)
VALUES (?1, ?2, ?3, ?4, ?5, ?6)
ON CONFLICT(id) DO UPDATE SET
    username = excluded.username,
    display_name = excluded.display_name,
    avatar_media_id = excluded.avatar_media_id,
    is_blocked = excluded.is_blocked,
    updated_at_ms = excluded.updated_at_ms
";

const SQL_UPSERT_CONVERSATION: &str = r"
INSERT INTO conversations (
    id, conv_type, title, avatar_media_id, my_role, current_epoch,
    server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
    last_message_preview, last_message_at_ms, updated_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
ON CONFLICT(id) DO UPDATE SET
    conv_type = excluded.conv_type,
    title = excluded.title,
    avatar_media_id = excluded.avatar_media_id,
    my_role = excluded.my_role,
    current_epoch = excluded.current_epoch,
    server_head_seq = excluded.server_head_seq,
    last_read_seq_id = excluded.last_read_seq_id,
    unread_count = excluded.unread_count,
    muted_until_ms = excluded.muted_until_ms,
    last_message_preview = excluded.last_message_preview,
    last_message_at_ms = excluded.last_message_at_ms,
    updated_at_ms = excluded.updated_at_ms
";

const SQL_DELETE_CONVERSATION: &str = "DELETE FROM conversations WHERE id = ?1";

const SQL_UPSERT_CONVERSATION_MEMBER: &str = r"
INSERT INTO conversation_members_cache (conversation_id, user_id, role, joined_at_ms)
VALUES (?1, ?2, ?3, ?4)
ON CONFLICT(conversation_id, user_id) DO UPDATE SET
    role = excluded.role,
    joined_at_ms = excluded.joined_at_ms
";

const SQL_REMOVE_CONVERSATION_MEMBER: &str = r"
DELETE FROM conversation_members_cache
WHERE conversation_id = ?1 AND user_id = ?2
";

const SQL_UPSERT_SYNC_STATE: &str = r"
INSERT INTO sync_state (
    conversation_id, timeline_epoch, local_last_seq,
    gap_fill_from_seq, gap_fill_to_seq, sync_status, last_synced_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
ON CONFLICT(conversation_id) DO UPDATE SET
    timeline_epoch = excluded.timeline_epoch,
    local_last_seq = excluded.local_last_seq,
    gap_fill_from_seq = excluded.gap_fill_from_seq,
    gap_fill_to_seq = excluded.gap_fill_to_seq,
    sync_status = excluded.sync_status,
    last_synced_at_ms = excluded.last_synced_at_ms
";

const SQL_UPSERT_MEDIA_CACHE: &str = r"
INSERT INTO media_cache (
    media_id, conversation_id, file_name, mime_type, size_bytes,
    width, height, local_path, thumbnail_path, download_status,
    last_accessed_at_ms, media_kind, usage_scope, origin_kind,
    expires_at_ms, sha256_hex, is_encrypted, pinned
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
ON CONFLICT(media_id) DO UPDATE SET
    conversation_id = COALESCE(excluded.conversation_id, media_cache.conversation_id),
    file_name = excluded.file_name,
    mime_type = excluded.mime_type,
    size_bytes = CASE WHEN excluded.size_bytes > 0 THEN excluded.size_bytes ELSE media_cache.size_bytes END,
    width = COALESCE(excluded.width, media_cache.width),
    height = COALESCE(excluded.height, media_cache.height),
    local_path = COALESCE(excluded.local_path, media_cache.local_path),
    thumbnail_path = COALESCE(excluded.thumbnail_path, media_cache.thumbnail_path),
    download_status = excluded.download_status,
    last_accessed_at_ms = MAX(excluded.last_accessed_at_ms, media_cache.last_accessed_at_ms),
    media_kind = CASE WHEN excluded.media_kind != 'FILE' THEN excluded.media_kind ELSE media_cache.media_kind END,
    usage_scope = excluded.usage_scope,
    origin_kind = excluded.origin_kind,
    expires_at_ms = COALESCE(excluded.expires_at_ms, media_cache.expires_at_ms),
    sha256_hex = COALESCE(excluded.sha256_hex, media_cache.sha256_hex),
    is_encrypted = MAX(excluded.is_encrypted, media_cache.is_encrypted),
    pinned = MAX(excluded.pinned, media_cache.pinned)
";

const SQL_EVICT_MEDIA_CACHE_ENTRY: &str = r"
UPDATE media_cache
SET local_path = NULL,
    thumbnail_path = NULL,
    download_status = 'NOT_DOWNLOADED'
WHERE media_id = ?1
";

const SQL_DELETE_MEDIA_CACHE_ENTRY: &str = "DELETE FROM media_cache WHERE media_id = ?1";

pub(super) fn delete_media_cache_entry(
    conn: &mut Connection,
    media_id: &str,
) -> Result<bool, StorageError> {
    exec_immediate(conn, |tx| {
        let changed = tx.execute(SQL_DELETE_MEDIA_CACHE_ENTRY, params![media_id])?;
        Ok(changed > 0)
    })
}

pub(super) fn evict_media_cache_entries(
    conn: &mut Connection,
    media_ids: &[String],
) -> Result<usize, StorageError> {
    exec_immediate(conn, |tx| {
        let mut stmt = tx.prepare_cached(SQL_EVICT_MEDIA_CACHE_ENTRY)?;
        let mut evicted = 0_usize;
        for media_id in media_ids {
            evicted = evicted.saturating_add(stmt.execute(params![media_id])?);
        }
        Ok(evicted)
    })
}

pub(super) fn exec_immediate<T, F>(conn: &mut Connection, op: F) -> Result<T, StorageError>
where
    F: FnOnce(&rusqlite::Transaction<'_>) -> Result<T, StorageError>,
{
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = op(&tx)?;
    tx.commit()?;
    Ok(result)
}

pub(super) fn set_local_meta(
    conn: &mut Connection,
    key: &str,
    value: &str,
) -> Result<(), StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(SQL_SET_LOCAL_META, params![key, value])?;
        Ok(())
    })
}

pub(super) fn delete_local_meta(conn: &mut Connection, key: &str) -> Result<(), StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(SQL_DELETE_LOCAL_META, params![key])?;
        Ok(())
    })
}

pub(super) fn upsert_user_cache(
    conn: &mut Connection,
    user: &UserCacheRecord,
) -> Result<(), StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(
            SQL_UPSERT_USER_CACHE,
            params![
                user.id,
                user.username,
                user.display_name,
                user.avatar_media_id,
                i64::from(user.is_blocked),
                user.updated_at_ms
            ],
        )?;
        Ok(())
    })
}

pub(super) fn upsert_conversation(
    conn: &mut Connection,
    row: &ConversationRow,
) -> Result<(), StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(
            SQL_UPSERT_CONVERSATION,
            params![
                row.id,
                row.conv_type,
                row.title,
                row.avatar_media_id,
                row.my_role,
                row.current_epoch,
                row.server_head_seq,
                row.last_read_seq_id,
                row.unread_count,
                row.muted_until_ms,
                row.last_message_preview,
                row.last_message_at_ms,
                row.updated_at_ms
            ],
        )?;
        Ok(())
    })
}

pub(super) fn delete_conversation(
    conn: &mut Connection,
    conversation_id: &str,
) -> Result<(), StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(SQL_DELETE_CONVERSATION, params![conversation_id])?;
        Ok(())
    })
}

pub(super) fn upsert_conversation_member(
    conn: &mut Connection,
    member: &ConversationMemberRow,
) -> Result<(), StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(
            SQL_UPSERT_CONVERSATION_MEMBER,
            params![
                member.conversation_id,
                member.user_id,
                member.role,
                member.joined_at_ms
            ],
        )?;
        Ok(())
    })
}

pub(super) fn remove_conversation_member(
    conn: &mut Connection,
    conversation_id: &str,
    user_id: &str,
) -> Result<(), StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(
            SQL_REMOVE_CONVERSATION_MEMBER,
            params![conversation_id, user_id],
        )?;
        Ok(())
    })
}

pub(super) fn upsert_sync_state(
    conn: &mut Connection,
    state: &SyncStateRow,
) -> Result<(), StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(
            SQL_UPSERT_SYNC_STATE,
            params![
                state.conversation_id,
                state.timeline_epoch,
                state.local_last_seq,
                state.gap_fill_from_seq,
                state.gap_fill_to_seq,
                state.sync_status,
                state.last_synced_at_ms
            ],
        )?;
        Ok(())
    })
}

pub(super) fn upsert_media_cache(
    conn: &mut Connection,
    media: &MediaCacheRow,
) -> Result<(), StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(
            SQL_UPSERT_MEDIA_CACHE,
            params![
                media.media_id,
                media.conversation_id,
                media.file_name,
                media.mime_type,
                media.size_bytes,
                media.width,
                media.height,
                media.local_path,
                media.thumbnail_path,
                media.download_status,
                media.last_accessed_at_ms,
                media.media_kind,
                media.usage_scope,
                media.origin_kind,
                media.expires_at_ms,
                media.sha256_hex,
                i64::from(media.is_encrypted),
                i64::from(media.pinned),
            ],
        )?;
        Ok(())
    })
}

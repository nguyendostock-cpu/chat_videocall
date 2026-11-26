//! `rusqlite::Row` mappers for [`super::SqliteReadOnlyPool`] queries.

use rusqlite::Row;

use crate::storage::{
    ConversationRow, MediaCacheRow, MessageRow, OutboxItemRow, SyncStateRow, UserCacheRecord,
};

pub(super) fn map_user_cache(row: &Row<'_>) -> rusqlite::Result<UserCacheRecord> {
    let is_blocked: i64 = row.get(4)?;
    Ok(UserCacheRecord {
        id: row.get(0)?,
        username: row.get(1)?,
        display_name: row.get(2)?,
        avatar_media_id: row.get(3)?,
        is_blocked: is_blocked != 0,
        updated_at_ms: row.get(5)?,
    })
}

pub(super) fn map_conversation(row: &Row<'_>) -> rusqlite::Result<ConversationRow> {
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

pub(super) fn map_sync_state(row: &Row<'_>) -> rusqlite::Result<SyncStateRow> {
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

pub(super) fn map_message(row: &Row<'_>) -> rusqlite::Result<MessageRow> {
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

pub(super) fn map_outbox_item(row: &Row<'_>) -> rusqlite::Result<OutboxItemRow> {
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

pub(crate) fn map_media_cache(row: &Row<'_>) -> rusqlite::Result<MediaCacheRow> {
    let is_encrypted: i64 = row.get(16)?;
    let pinned: i64 = row.get(17)?;
    Ok(MediaCacheRow {
        media_id: row.get(0)?,
        conversation_id: row.get(1)?,
        file_name: row.get(2)?,
        mime_type: row.get(3)?,
        size_bytes: row.get(4)?,
        width: row.get(5)?,
        height: row.get(6)?,
        local_path: row.get(7)?,
        thumbnail_path: row.get(8)?,
        download_status: row.get(9)?,
        last_accessed_at_ms: row.get(10)?,
        media_kind: row.get(11)?,
        usage_scope: row.get(12)?,
        origin_kind: row.get(13)?,
        expires_at_ms: row.get(14)?,
        sha256_hex: row.get(15)?,
        is_encrypted: is_encrypted != 0,
        pinned: pinned != 0,
    })
}

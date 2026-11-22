//! Local-first timeline pagination, optimistic send/retry/edit/revoke, read receipts & FTS5 `vi_norm` search.

use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::storage::{ConversationRow, TimelineCursor};

use super::dto_chat::{FtsSearchHitDto, MessageDto, MessageTypeDto, PageDirectionDto};
use super::error::{CoreError, CoreErrorCode};
use super::mappers::{map_fts_hit, map_message_row, to_storage_page_direction};
use super::runtime::get_runtime;

const MAX_PAGE_LIMIT: u32 = 200;

const SQL_GET_ANCHOR_CURSOR: &str = r"
SELECT timeline_epoch, seq_id, seq_sub_order, local_rowid
FROM messages
WHERE conversation_id = ?1 AND local_rowid = ?2
";

const SQL_GET_CONVERSATION_ROW: &str = r"
SELECT id, conv_type, title, avatar_media_id, my_role, current_epoch,
       server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
       last_message_preview, last_message_at_ms, updated_at_ms
FROM conversations
WHERE id = ?1
";

/// Queries a keyset-paginated slice of messages from local `SQLite` (`idx_messages_timeline_page`).
pub async fn get_messages_page(
    conv_id: String,
    anchor_rowid: Option<i64>,
    direction: PageDirectionDto,
    limit: u32,
) -> Result<Vec<MessageDto>, CoreError> {
    if conv_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let clamped = limit.clamp(1, MAX_PAGE_LIMIT);
    let cursor = match anchor_rowid {
        Some(rowid) => lookup_anchor_cursor(&rt, &conv_id, rowid).await?,
        None => None,
    };

    let mut rows = rt
        .storage()
        .reader()
        .get_messages_page(
            &conv_id,
            cursor,
            to_storage_page_direction(direction),
            clamped,
        )
        .await?;

    if anchor_rowid.is_none() {
        let mut pending = rt.storage().reader().get_pending_messages(&conv_id).await?;
        pending.reverse();
        pending.append(&mut rows);
        rows = pending;
    }

    Ok(rows.into_iter().map(map_message_row).collect())
}

/// Persists an optimistic `SENDING` text message + `outbox_queue` item (`0 ms` perceived latency).
pub async fn send_text_message(
    conv_id: String,
    body_text: String,
    reply_to_msg_id: Option<String>,
) -> Result<MessageDto, CoreError> {
    if conv_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis();
    let sender_id = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    let enqueued = rt
        .outbox()
        .enqueue_text_message(
            &conv_id,
            &sender_id,
            &body_text,
            reply_to_msg_id.clone(),
            now_ms,
        )
        .await?;
    let epoch = rt
        .storage()
        .reader()
        .get_sync_state(&conv_id)
        .await?
        .and_then(|s| u32::try_from(s.timeline_epoch.max(1)).ok())
        .unwrap_or(1);
    rt.spawn_outbox_drain();

    Ok(MessageDto {
        local_rowid: enqueued.local_rowid,
        server_msg_id: None,
        client_msg_id: Some(enqueued.client_msg_id),
        conversation_id: conv_id,
        sender_id,
        msg_type: MessageTypeDto::Text,
        timeline_epoch: epoch,
        seq_id: None,
        seq_sub_order: 0,
        body_text: Some(body_text),
        media_id: None,
        media: None,
        reply_to_msg_id,
        send_status: enqueued.send_status,
        created_at_ms: enqueued.created_at_ms,
        edited_at_ms: None,
        revoked_at_ms: None,
        system_event: None,
        marker_kind: None,
    })
}

/// Re-queues a failed outbox message for immediate retry (`US-016`).
pub async fn retry_outbox_message(client_msg_id: String) -> Result<(), CoreError> {
    if client_msg_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis();
    let found = rt
        .outbox()
        .retry_outbox_message(&client_msg_id, now_ms)
        .await?;
    if !found {
        return Err(CoreError::from_code(CoreErrorCode::NotFound));
    }
    rt.spawn_outbox_drain();
    Ok(())
}

/// Enqueues a partition-keyed `EditMessageRequest` populated from local `SQLite` (`BLK-G2-03`).
pub async fn edit_message(
    conv_id: String,
    server_msg_id: String,
    new_body: String,
) -> Result<(), CoreError> {
    if conv_id.trim().is_empty() || server_msg_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis();
    let _ = rt
        .outbox()
        .enqueue_edit_message(conv_id, server_msg_id, new_body, now_ms)
        .await?;
    rt.spawn_outbox_drain();
    Ok(())
}

/// Enqueues a partition-keyed `RevokeMessageRequest` populated from local `SQLite` (`BLK-G2-03`).
pub async fn revoke_message(conv_id: String, server_msg_id: String) -> Result<(), CoreError> {
    if conv_id.trim().is_empty() || server_msg_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis();
    let _ = rt
        .outbox()
        .enqueue_revoke_message(conv_id, server_msg_id, now_ms)
        .await?;
    rt.spawn_outbox_drain();
    Ok(())
}

/// Records a read receipt into the `50–150 ms` `BatchReadAck` coalescer and updates local unread state.
pub async fn mark_conversation_read(conv_id: String, seq_id: u64) -> Result<(), CoreError> {
    if conv_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let epoch = rt
        .storage()
        .reader()
        .get_sync_state(&conv_id)
        .await?
        .and_then(|s| u32::try_from(s.timeline_epoch.max(1)).ok())
        .unwrap_or(1);
    let _ = rt
        .ack_batcher()
        .record_read(conv_id.clone(), epoch, seq_id)
        .await;

    let conv_lookup = conv_id.clone();
    if let Some(mut row) = load_conversation_row(&rt, conv_lookup).await? {
        let seq_i64 = i64::try_from(seq_id).unwrap_or(i64::MAX);
        if seq_i64 > row.last_read_seq_id {
            row.last_read_seq_id = seq_i64;
        }
        row.unread_count = 0;
        row.updated_at_ms = Utc::now().timestamp_millis();
        rt.storage().writer().upsert_conversation(row).await?;
    }
    Ok(())
}

/// Runs Vietnamese-normalized `FTS5` (`vi_norm`) full-text message search (`US-015`, `MED-G2-04`).
pub async fn search_messages_fts(
    query: String,
    conv_id: Option<String>,
    limit: u32,
    offset: u32,
) -> Result<Vec<FtsSearchHitDto>, CoreError> {
    let rt = get_runtime()?;
    let clamped = limit.clamp(1, MAX_PAGE_LIMIT);
    let hits = rt
        .storage()
        .reader()
        .search_messages_fts(&query, conv_id, clamped, offset)
        .await?;
    Ok(hits.into_iter().map(map_fts_hit).collect())
}

async fn lookup_anchor_cursor(
    rt: &super::runtime::CoreRuntime,
    conv_id: &str,
    rowid: i64,
) -> Result<Option<TimelineCursor>, CoreError> {
    let conv = conv_id.to_owned();
    let cursor = rt
        .storage()
        .reader()
        .execute(move |conn| {
            let row = conn
                .query_row(SQL_GET_ANCHOR_CURSOR, params![conv, rowid], |r| {
                    let timeline_epoch: i64 = r.get(0)?;
                    let seq_id: Option<i64> = r.get(1)?;
                    let seq_sub_order: i64 = r.get(2)?;
                    let local_rowid: i64 = r.get(3)?;
                    Ok(seq_id.map(|s| TimelineCursor {
                        timeline_epoch,
                        seq_id: s,
                        seq_sub_order,
                        local_rowid,
                    }))
                })
                .optional()?
                .flatten();
            Ok(row)
        })
        .await?;
    Ok(cursor)
}

async fn load_conversation_row(
    rt: &super::runtime::CoreRuntime,
    conv_id: String,
) -> Result<Option<ConversationRow>, CoreError> {
    let row = rt
        .storage()
        .reader()
        .execute(move |conn| {
            let found = conn
                .query_row(SQL_GET_CONVERSATION_ROW, params![conv_id], |r| {
                    Ok(ConversationRow {
                        id: r.get(0)?,
                        conv_type: r.get(1)?,
                        title: r.get(2)?,
                        avatar_media_id: r.get(3)?,
                        my_role: r.get(4)?,
                        current_epoch: r.get(5)?,
                        server_head_seq: r.get(6)?,
                        last_read_seq_id: r.get(7)?,
                        unread_count: r.get(8)?,
                        muted_until_ms: r.get(9)?,
                        last_message_preview: r.get(10)?,
                        last_message_at_ms: r.get(11)?,
                        updated_at_ms: r.get(12)?,
                    })
                })
                .optional()?;
            Ok(found)
        })
        .await?;
    Ok(row)
}

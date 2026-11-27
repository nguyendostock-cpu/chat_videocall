//! `SQLite` write operations for `messages`, timeline markers, and `outbox_queue`.

use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior, params};

use crate::storage::preview_backfill::recompute_conversation_preview_in_tx;
use crate::storage::{NewMessageRecord, NewOutboxItem, StorageError};

use super::commands::CancelledOutboxItem;
use super::conversations_sql::exec_immediate;

const SQL_INSERT_MESSAGE: &str = r"
INSERT INTO messages (
    server_msg_id, client_msg_id, conversation_id, timeline_epoch,
    seq_id, seq_sub_order, sender_id, msg_type, body_text, media_id,
    reply_to_msg_id, metadata_json, send_status, edited_at_ms,
    revoked_at_ms, created_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
";

const SQL_UPSERT_MESSAGE_BATCH: &str = r"
INSERT INTO messages (
    server_msg_id, client_msg_id, conversation_id, timeline_epoch,
    seq_id, seq_sub_order, sender_id, msg_type, body_text, media_id,
    reply_to_msg_id, metadata_json, send_status, edited_at_ms,
    revoked_at_ms, created_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
ON CONFLICT(conversation_id, client_msg_id) DO UPDATE SET
    server_msg_id = COALESCE(excluded.server_msg_id, messages.server_msg_id),
    timeline_epoch = excluded.timeline_epoch,
    seq_id = COALESCE(excluded.seq_id, messages.seq_id),
    body_text = excluded.body_text,
    metadata_json = excluded.metadata_json,
    send_status = excluded.send_status,
    edited_at_ms = excluded.edited_at_ms,
    revoked_at_ms = excluded.revoked_at_ms
";

const SQL_INSERT_OR_IGNORE_MARKER: &str = r"
INSERT OR IGNORE INTO messages (
    server_msg_id, client_msg_id, conversation_id, timeline_epoch,
    seq_id, seq_sub_order, sender_id, msg_type, body_text, media_id,
    reply_to_msg_id, metadata_json, send_status, edited_at_ms,
    revoked_at_ms, created_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
";

const SQL_ACK_OPTIMISTIC_MESSAGE: &str = r"
UPDATE messages
SET server_msg_id = ?1,
    timeline_epoch = ?2,
    seq_id = ?3,
    send_status = 'SENT'
WHERE conversation_id = ?4 AND client_msg_id = ?5
";

const SQL_EDIT_MESSAGE: &str = r"
UPDATE messages
SET body_text = ?1,
    edited_at_ms = ?2,
    metadata_json = COALESCE(?3, metadata_json)
WHERE conversation_id = ?4
  AND server_msg_id = ?5
  AND revoked_at_ms IS NULL
  AND (edited_at_ms IS NULL OR edited_at_ms <= ?2)
";

const SQL_REVOKE_MESSAGE: &str = r"
UPDATE messages
SET revoked_at_ms = ?1
WHERE conversation_id = ?2 AND server_msg_id = ?3
";

const SQL_ENQUEUE_OUTBOX: &str = r"
INSERT INTO outbox_queue (
    client_msg_id, conversation_id, payload_type, payload_blob,
    local_file_path, status, attempt_count, next_retry_at_ms, created_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, 'PENDING', 0, ?6, ?7)
";

const SQL_UPDATE_OUTBOX_STATE: &str = r"
UPDATE outbox_queue
SET status = ?1,
    attempt_count = ?2,
    next_retry_at_ms = ?3,
    last_error_code = ?4
WHERE client_msg_id = ?5
";

const SQL_DELETE_OUTBOX_ITEM: &str = "DELETE FROM outbox_queue WHERE client_msg_id = ?1";

const SQL_BIND_OUTBOX_MEDIA_PAYLOAD: &str = r"
UPDATE outbox_queue
SET payload_blob = ?1,
    local_file_path = NULL
WHERE client_msg_id = ?2 AND conversation_id = ?3
";

const SQL_BIND_MESSAGE_MEDIA: &str = r"
UPDATE messages
SET media_id = ?1,
    metadata_json = ?2
WHERE conversation_id = ?3 AND client_msg_id = ?4
";

const SQL_DELETE_TEMP_MEDIA_CACHE: &str =
    "DELETE FROM media_cache WHERE media_id = ?1 AND media_id != ?2";

const SQL_SELECT_OUTBOX_FOR_CANCEL: &str = "SELECT conversation_id, payload_type, local_file_path FROM outbox_queue WHERE client_msg_id = ?1";
const SQL_SELECT_MSG_SEQ_FOR_CANCEL: &str =
    "SELECT seq_id FROM messages WHERE conversation_id = ?1 AND client_msg_id = ?2";
const SQL_SELECT_TEMP_CACHE_PATHS: &str =
    "SELECT local_path, thumbnail_path FROM media_cache WHERE media_id = ?1";
const SQL_DELETE_UNCOMMITTED_MESSAGE: &str =
    "DELETE FROM messages WHERE conversation_id = ?1 AND client_msg_id = ?2 AND seq_id IS NULL";
const SQL_DELETE_MEDIA_CACHE_BY_ID: &str = "DELETE FROM media_cache WHERE media_id = ?1";

pub(super) fn insert_message(
    conn: &mut Connection,
    msg: &NewMessageRecord,
) -> Result<i64, StorageError> {
    exec_immediate(conn, |tx| {
        insert_message_sql(tx, msg)?;
        Ok(tx.last_insert_rowid())
    })
}

pub(super) fn exec_messages_batch(
    conn: &mut Connection,
    messages: &[NewMessageRecord],
    chunk_size: usize,
) -> Result<usize, StorageError> {
    let mut processed = 0_usize;

    for chunk in messages.chunks(chunk_size) {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut stmt = tx.prepare_cached(SQL_UPSERT_MESSAGE_BATCH)?;
            for msg in chunk {
                stmt.execute(message_params(msg))?;
                processed = processed.saturating_add(1);
            }
        }
        tx.commit()?;
    }

    Ok(processed)
}

pub(super) fn ack_optimistic_message(
    conn: &mut Connection,
    conversation_id: &str,
    client_msg_id: &str,
    server_msg_id: &str,
    timeline_epoch: i64,
    seq_id: i64,
) -> Result<bool, StorageError> {
    exec_immediate(conn, |tx| {
        let changed = tx.execute(
            SQL_ACK_OPTIMISTIC_MESSAGE,
            params![
                server_msg_id,
                timeline_epoch,
                seq_id,
                conversation_id,
                client_msg_id
            ],
        )?;
        Ok(changed > 0)
    })
}

pub(super) fn edit_message(
    conn: &mut Connection,
    conversation_id: &str,
    server_msg_id: &str,
    new_body_text: Option<&str>,
    edited_at_ms: i64,
    new_metadata_json: Option<&str>,
) -> Result<bool, StorageError> {
    exec_immediate(conn, |tx| {
        let changed = tx.execute(
            SQL_EDIT_MESSAGE,
            params![
                new_body_text,
                edited_at_ms,
                new_metadata_json,
                conversation_id,
                server_msg_id
            ],
        )?;
        Ok(changed > 0)
    })
}

pub(super) fn revoke_message(
    conn: &mut Connection,
    conversation_id: &str,
    server_msg_id: &str,
    revoked_at_ms: i64,
) -> Result<bool, StorageError> {
    exec_immediate(conn, |tx| {
        let changed = tx.execute(
            SQL_REVOKE_MESSAGE,
            params![revoked_at_ms, conversation_id, server_msg_id],
        )?;
        Ok(changed > 0)
    })
}

pub(super) fn insert_timeline_marker(
    conn: &mut Connection,
    marker: &NewMessageRecord,
) -> Result<bool, StorageError> {
    exec_immediate(conn, |tx| {
        if marker.seq_sub_order != 1 {
            return Err(StorageError::InvalidInput(
                "timeline marker must have seq_sub_order = 1".to_owned(),
            ));
        }
        if marker.seq_id.is_none() {
            insert_message_sql(tx, marker)?;
        }
        let changed = tx.execute(SQL_INSERT_OR_IGNORE_MARKER, message_params(marker))?;
        Ok(changed > 0)
    })
}

pub(super) fn enqueue_outbox(
    conn: &mut Connection,
    item: &NewOutboxItem,
) -> Result<i64, StorageError> {
    exec_immediate(conn, |tx| {
        tx.execute(
            SQL_ENQUEUE_OUTBOX,
            params![
                item.client_msg_id,
                item.conversation_id,
                item.payload_type,
                item.payload_blob,
                item.local_file_path,
                item.next_retry_at_ms,
                item.created_at_ms
            ],
        )?;
        Ok(tx.last_insert_rowid())
    })
}

pub(super) fn update_outbox_state(
    conn: &mut Connection,
    client_msg_id: &str,
    status: &str,
    attempt_count: i64,
    next_retry_at_ms: i64,
    last_error_code: Option<&str>,
) -> Result<bool, StorageError> {
    exec_immediate(conn, |tx| {
        let changed = tx.execute(
            SQL_UPDATE_OUTBOX_STATE,
            params![
                status,
                attempt_count,
                next_retry_at_ms,
                last_error_code,
                client_msg_id
            ],
        )?;
        Ok(changed > 0)
    })
}

pub(super) fn delete_outbox_item(
    conn: &mut Connection,
    client_msg_id: &str,
) -> Result<bool, StorageError> {
    exec_immediate(conn, |tx| {
        let changed = tx.execute(SQL_DELETE_OUTBOX_ITEM, params![client_msg_id])?;
        Ok(changed > 0)
    })
}

pub(super) fn bind_uploaded_media_to_outbox(
    conn: &mut Connection,
    conversation_id: &str,
    client_msg_id: &str,
    media_id: &str,
    metadata_json: &str,
    payload_blob: &[u8],
) -> Result<bool, StorageError> {
    exec_immediate(conn, |tx| {
        let outbox_changed = tx.execute(
            SQL_BIND_OUTBOX_MEDIA_PAYLOAD,
            params![payload_blob, client_msg_id, conversation_id],
        )?;
        if outbox_changed == 0 {
            return Ok(false);
        }
        let _ = tx.execute(
            SQL_BIND_MESSAGE_MEDIA,
            params![media_id, metadata_json, conversation_id, client_msg_id],
        )?;
        let _ = tx.execute(
            SQL_DELETE_TEMP_MEDIA_CACHE,
            params![client_msg_id, media_id],
        )?;
        Ok(true)
    })
}

pub(super) fn cancel_pending_outbox_message(
    conn: &mut Connection,
    client_msg_id: &str,
    current_user_id: Option<&str>,
    payload_type_filter: Option<&str>,
) -> Result<Option<CancelledOutboxItem>, StorageError> {
    exec_immediate(conn, |tx| {
        let Some((conversation_id, payload_type, local_file_path)) = tx
            .query_row(SQL_SELECT_OUTBOX_FOR_CANCEL, params![client_msg_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .optional()?
        else {
            return Ok(None);
        };
        if let Some(expected) = payload_type_filter
            && payload_type != expected
        {
            return Ok(None);
        }
        let committed_seq: Option<Option<i64>> = tx
            .query_row(
                SQL_SELECT_MSG_SEQ_FOR_CANCEL,
                params![&conversation_id, client_msg_id],
                |r| r.get(0),
            )
            .optional()?;
        if matches!(committed_seq, Some(Some(_))) {
            return Ok(None);
        }

        let cache_paths: Option<(Option<String>, Option<String>)> = tx
            .query_row(SQL_SELECT_TEMP_CACHE_PATHS, params![client_msg_id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;

        let _ = tx.execute(SQL_DELETE_OUTBOX_ITEM, params![client_msg_id])?;
        let _ = tx.execute(
            SQL_DELETE_UNCOMMITTED_MESSAGE,
            params![&conversation_id, client_msg_id],
        )?;
        let _ = tx.execute(SQL_DELETE_MEDIA_CACHE_BY_ID, params![client_msg_id])?;
        let _ = recompute_conversation_preview_in_tx(tx, &conversation_id, current_user_id)?;

        let (media_cache_local_path, media_cache_thumbnail_path) =
            cache_paths.unwrap_or((None, None));
        Ok(Some(CancelledOutboxItem {
            conversation_id,
            local_file_path,
            media_cache_local_path,
            media_cache_thumbnail_path,
        }))
    })
}

fn insert_message_sql(
    tx: &rusqlite::Transaction<'_>,
    msg: &NewMessageRecord,
) -> Result<(), StorageError> {
    tx.execute(SQL_INSERT_MESSAGE, message_params(msg))?;
    Ok(())
}

fn message_params(msg: &NewMessageRecord) -> [&dyn rusqlite::ToSql; 16] {
    [
        &msg.server_msg_id,
        &msg.client_msg_id,
        &msg.conversation_id,
        &msg.timeline_epoch,
        &msg.seq_id,
        &msg.seq_sub_order,
        &msg.sender_id,
        &msg.msg_type,
        &msg.body_text,
        &msg.media_id,
        &msg.reply_to_msg_id,
        &msg.metadata_json,
        &msg.send_status,
        &msg.edited_at_ms,
        &msg.revoked_at_ms,
        &msg.created_at_ms,
    ]
}

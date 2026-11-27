//! `SQLite` write operations for `outbox_queue` and pending media upload binding/cancellation.

use rusqlite::{Connection, OptionalExtension as _, params};

use crate::storage::preview_backfill::recompute_conversation_preview_in_tx;
use crate::storage::{NewOutboxItem, StorageError};

use super::commands::CancelledOutboxItem;
use super::conversations_sql::exec_immediate;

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
    cid: &str,
    cli: &str,
    mid: &str,
    meta: &str,
    blob: &[u8],
) -> Result<bool, StorageError> {
    exec_immediate(conn, |tx| {
        if tx.execute(SQL_BIND_OUTBOX_MEDIA_PAYLOAD, params![blob, cli, cid])? == 0 {
            return Ok(false);
        }
        let _ = tx.execute(SQL_BIND_MESSAGE_MEDIA, params![mid, meta, cid, cli])?;
        let _ = tx.execute(SQL_DELETE_TEMP_MEDIA_CACHE, params![cli, mid])?;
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

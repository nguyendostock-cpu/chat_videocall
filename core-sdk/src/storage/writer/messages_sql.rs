//! `SQLite` write operations for `messages` and timeline markers (with E2EE key/plaintext
//! preservation on `ON CONFLICT(conversation_id, client_msg_id) DO UPDATE`).

use rusqlite::{Connection, TransactionBehavior, params};

use crate::storage::{NewMessageRecord, StorageError};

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
    body_text = CASE
        WHEN excluded.revoked_at_ms IS NOT NULL THEN NULL
        WHEN messages.revoked_at_ms IS NULL
         AND COALESCE(json_extract(messages.metadata_json, '$.e2ee_desync'), 0) = 0
         AND (
             (
                 json_extract(messages.metadata_json, '$.e2ee_media.file_key_b64') IS NOT NULL
                 AND json_extract(excluded.metadata_json, '$.e2ee_media.file_key_b64') IS NULL
             )
             OR (
                 COALESCE(json_extract(excluded.metadata_json, '$.e2ee_desync'), 0) = 1
                 AND (
                     messages.body_text IS NOT NULL
                     OR json_extract(messages.metadata_json, '$.e2ee_media.file_key_b64') IS NOT NULL
                 )
             )
         )
        THEN messages.body_text
        ELSE excluded.body_text
    END,
    media_id = CASE
        WHEN excluded.revoked_at_ms IS NOT NULL THEN NULL
        WHEN messages.revoked_at_ms IS NULL
         AND COALESCE(json_extract(messages.metadata_json, '$.e2ee_desync'), 0) = 0
         AND COALESCE(json_extract(excluded.metadata_json, '$.e2ee_desync'), 0) = 1
         AND (
             messages.body_text IS NOT NULL
             OR json_extract(messages.metadata_json, '$.e2ee_media.file_key_b64') IS NOT NULL
         )
        THEN messages.media_id
        WHEN COALESCE(json_extract(excluded.metadata_json, '$.e2ee_desync'), 0) = 1 THEN NULL
        ELSE COALESCE(excluded.media_id, messages.media_id)
    END,
    metadata_json = CASE
        WHEN excluded.revoked_at_ms IS NOT NULL THEN excluded.metadata_json
        WHEN messages.revoked_at_ms IS NULL
         AND COALESCE(json_extract(messages.metadata_json, '$.e2ee_desync'), 0) = 0
         AND (
             (
                 json_extract(messages.metadata_json, '$.e2ee_media.file_key_b64') IS NOT NULL
                 AND json_extract(excluded.metadata_json, '$.e2ee_media.file_key_b64') IS NULL
             )
             OR (
                 COALESCE(json_extract(excluded.metadata_json, '$.e2ee_desync'), 0) = 1
                 AND (
                     messages.body_text IS NOT NULL
                     OR json_extract(messages.metadata_json, '$.e2ee_media.file_key_b64') IS NOT NULL
                 )
             )
         )
        THEN messages.metadata_json
        ELSE excluded.metadata_json
    END,
    send_status = CASE WHEN messages.seq_id IS NOT NULL THEN messages.send_status ELSE excluded.send_status END,
    edited_at_ms = CASE
        WHEN excluded.revoked_at_ms IS NOT NULL THEN excluded.edited_at_ms
        WHEN messages.revoked_at_ms IS NULL
         AND COALESCE(json_extract(messages.metadata_json, '$.e2ee_desync'), 0) = 0
         AND (
             (
                 json_extract(messages.metadata_json, '$.e2ee_media.file_key_b64') IS NOT NULL
                 AND json_extract(excluded.metadata_json, '$.e2ee_media.file_key_b64') IS NULL
             )
             OR (
                 COALESCE(json_extract(excluded.metadata_json, '$.e2ee_desync'), 0) = 1
                 AND (
                     messages.body_text IS NOT NULL
                     OR json_extract(messages.metadata_json, '$.e2ee_media.file_key_b64') IS NOT NULL
                 )
             )
         )
        THEN messages.edited_at_ms
        ELSE excluded.edited_at_ms
    END,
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
    metadata_json = COALESCE(?3, metadata_json),
    send_status = CASE
        WHEN COALESCE(json_extract(COALESCE(?3, metadata_json), '$.e2ee_desync'), 0) = 0 THEN 'SENT'
        ELSE send_status
    END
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

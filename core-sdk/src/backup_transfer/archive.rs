//! Snapshot extraction and atomic deduplicating import with `RevocationTombstone` enforcement
//! and `FTS5` `vi_norm` re-indexing (`US-032` AC#2–#3).

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::storage::{
    CURRENT_SCHEMA_VERSION, read_current_user_id_in_tx, recompute_all_conversation_previews_in_tx,
};

use super::BackupTransferError;

/// Portable backup payload format version decoupled from `SQLite` `CURRENT_SCHEMA_VERSION`.
pub const BACKUP_PAYLOAD_FORMAT_VERSION: u32 = 2;

const SQL_SELECT_CONVERSATIONS: &str = "SELECT id, conv_type, title, avatar_media_id, my_role, current_epoch, server_head_seq, last_read_seq_id, unread_count, muted_until_ms, last_message_preview, last_message_at_ms, updated_at_ms FROM conversations ORDER BY id ASC";

const SQL_SELECT_MESSAGES: &str = "SELECT server_msg_id, client_msg_id, conversation_id, timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type, body_text, media_id, reply_to_msg_id, metadata_json, send_status, edited_at_ms, revoked_at_ms, created_at_ms FROM messages ORDER BY conversation_id ASC, timeline_epoch ASC, COALESCE(seq_id, 0) ASC, local_rowid ASC";

const SQL_UPSERT_CONVERSATION_MERGE: &str = r"
INSERT INTO conversations (
    id, conv_type, title, avatar_media_id, my_role, current_epoch,
    server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
    last_message_preview, last_message_at_ms, updated_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
ON CONFLICT(id) DO UPDATE SET
    title = COALESCE(conversations.title, excluded.title),
    current_epoch = MAX(conversations.current_epoch, excluded.current_epoch),
    server_head_seq = MAX(conversations.server_head_seq, excluded.server_head_seq),
    last_read_seq_id = MAX(conversations.last_read_seq_id, excluded.last_read_seq_id),
    updated_at_ms = MAX(conversations.updated_at_ms, excluded.updated_at_ms)
";

const SQL_FIND_DUP_BY_SERVER_ID: &str =
    "SELECT local_rowid FROM messages WHERE server_msg_id = ?1 LIMIT 1";

const SQL_FIND_DUP_BY_EPOCH_SEQ: &str = r"
SELECT local_rowid FROM messages
WHERE conversation_id = ?1 AND timeline_epoch = ?2 AND seq_id = ?3 AND seq_sub_order = 0
LIMIT 1
";

const SQL_FIND_DUP_BY_CLIENT_ID: &str =
    "SELECT local_rowid FROM messages WHERE conversation_id = ?1 AND client_msg_id = ?2 LIMIT 1";

const SQL_INSERT_IMPORTED_MESSAGE: &str = r"
INSERT INTO messages (
    server_msg_id, client_msg_id, conversation_id, timeline_epoch,
    seq_id, seq_sub_order, sender_id, msg_type, body_text, media_id,
    reply_to_msg_id, metadata_json, send_status, edited_at_ms,
    revoked_at_ms, created_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
";

const SQL_APPLY_TOMBSTONE_BY_ROWID: &str = r"
UPDATE messages
SET revoked_at_ms = COALESCE(revoked_at_ms, ?1)
WHERE local_rowid = ?2 AND revoked_at_ms IS NULL
";

const SQL_APPLY_TOMBSTONE_MATCH: &str = r"
UPDATE messages
SET revoked_at_ms = COALESCE(revoked_at_ms, ?1)
WHERE conversation_id = ?2
  AND revoked_at_ms IS NULL
  AND (
      (?3 IS NOT NULL AND server_msg_id = ?3)
      OR (timeline_epoch = ?4 AND seq_id = ?5 AND seq_sub_order = 0)
  )
";

const SQL_REBUILD_FTS5: &str = "INSERT INTO fts_messages(fts_messages) VALUES('rebuild')";

/// Portable representation of a `conversations` row inside a backup or LAN transfer archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedConversation {
    pub id: String,
    pub conv_type: String,
    pub title: Option<String>,
    pub avatar_media_id: Option<String>,
    pub my_role: String,
    pub current_epoch: i64,
    pub server_head_seq: i64,
    pub last_read_seq_id: i64,
    pub unread_count: i64,
    pub muted_until_ms: Option<i64>,
    pub last_message_preview: Option<String>,
    pub last_message_at_ms: Option<i64>,
    pub updated_at_ms: i64,
}

/// Portable representation of a `messages` row inside a backup or LAN transfer archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedMessage {
    pub server_msg_id: Option<String>,
    pub client_msg_id: String,
    pub conversation_id: String,
    pub timeline_epoch: i64,
    pub seq_id: Option<i64>,
    pub seq_sub_order: i64,
    pub sender_id: String,
    pub msg_type: String,
    pub body_text: Option<String>,
    pub media_id: Option<String>,
    pub reply_to_msg_id: Option<String>,
    pub metadata_json: String,
    pub send_status: String,
    pub edited_at_ms: Option<i64>,
    pub revoked_at_ms: Option<i64>,
    pub created_at_ms: i64,
}

/// Revocation tombstone applied during backup/LAN history import so deleted messages never resurface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedTombstone {
    pub conversation_id: String,
    pub server_msg_id: Option<String>,
    pub timeline_epoch: i64,
    pub seq_id: i64,
    pub revoked_at_ms: i64,
}

/// Full portable history snapshot serialized before chunked AEAD encryption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupPayload {
    pub schema_version: u32,
    pub exported_at_ms: i64,
    pub conversations: Vec<ExportedConversation>,
    pub messages: Vec<ExportedMessage>,
    pub tombstones: Vec<ExportedTombstone>,
}

/// Summary counters returned after an atomic snapshot merge import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportReport {
    pub conversations_imported: usize,
    pub messages_inserted: usize,
    pub messages_deduplicated: usize,
    pub tombstones_applied: usize,
    pub fts_reindexed: bool,
}

/// Extracts conversations, messages, and derived revocation tombstones from a read connection.
pub fn extract_snapshot(
    conn: &Connection,
    exported_at_ms: i64,
) -> Result<BackupPayload, BackupTransferError> {
    let conversations = query_conversations(conn)?;
    let messages = query_messages(conn)?;
    let tombstones = derive_tombstones(&messages);

    Ok(BackupPayload {
        schema_version: BACKUP_PAYLOAD_FORMAT_VERSION,
        exported_at_ms,
        conversations,
        messages,
        tombstones,
    })
}

/// Atomically merges `payload` + `extra_tombstones` into `conn`, deduplicating by `server_msg_id`
/// and `(conversation_id, timeline_epoch, seq_id)`, enforcing tombstones, and rebuilding `FTS5`.
pub fn merge_snapshot_into_db(
    conn: &mut Connection,
    payload: &BackupPayload,
    extra_tombstones: &[ExportedTombstone],
) -> Result<ImportReport, BackupTransferError> {
    let max_ver = BACKUP_PAYLOAD_FORMAT_VERSION.max(CURRENT_SCHEMA_VERSION);
    if !(1..=max_ver).contains(&payload.schema_version) {
        return Err(BackupTransferError::InvalidInput(format!(
            "unsupported backup schema_version {}",
            payload.schema_version
        )));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let conversations_imported = merge_conversations(&tx, &payload.conversations)?;
    let (messages_inserted, messages_deduplicated) = merge_messages(&tx, &payload.messages)?;

    let mut tombstones_applied = apply_tombstones(&tx, &payload.tombstones)?;
    tombstones_applied =
        tombstones_applied.saturating_add(apply_tombstones(&tx, extra_tombstones)?);

    // Rebuild the External Content FTS5 index and recompute typed previews after tombstones.
    tx.execute(SQL_REBUILD_FTS5, [])?;
    let current_uid = read_current_user_id_in_tx(&tx)?;
    let _ = recompute_all_conversation_previews_in_tx(&tx, current_uid.as_deref())?;
    tx.commit()?;

    Ok(ImportReport {
        conversations_imported,
        messages_inserted,
        messages_deduplicated,
        tombstones_applied,
        fts_reindexed: true,
    })
}

fn query_conversations(
    conn: &Connection,
) -> Result<Vec<ExportedConversation>, BackupTransferError> {
    let mut stmt = conn.prepare_cached(SQL_SELECT_CONVERSATIONS)?;
    let mut out = Vec::new();
    let iter = stmt.query_map([], |r| {
        Ok(ExportedConversation {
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
    })?;
    for row in iter {
        out.push(row?);
    }
    Ok(out)
}

fn query_messages(conn: &Connection) -> Result<Vec<ExportedMessage>, BackupTransferError> {
    let mut stmt = conn.prepare_cached(SQL_SELECT_MESSAGES)?;
    let mut out = Vec::new();
    let iter = stmt.query_map([], |r| {
        Ok(ExportedMessage {
            server_msg_id: r.get(0)?,
            client_msg_id: r.get(1)?,
            conversation_id: r.get(2)?,
            timeline_epoch: r.get(3)?,
            seq_id: r.get(4)?,
            seq_sub_order: r.get(5)?,
            sender_id: r.get(6)?,
            msg_type: r.get(7)?,
            body_text: r.get(8)?,
            media_id: r.get(9)?,
            reply_to_msg_id: r.get(10)?,
            metadata_json: r.get(11)?,
            send_status: r.get(12)?,
            edited_at_ms: r.get(13)?,
            revoked_at_ms: r.get(14)?,
            created_at_ms: r.get(15)?,
        })
    })?;
    for row in iter {
        out.push(row?);
    }
    Ok(out)
}

fn derive_tombstones(messages: &[ExportedMessage]) -> Vec<ExportedTombstone> {
    messages
        .iter()
        .filter_map(|m| {
            let revoked_at_ms = m.revoked_at_ms?;
            let seq_id = m.seq_id.unwrap_or(0);
            Some(ExportedTombstone {
                conversation_id: m.conversation_id.clone(),
                server_msg_id: m.server_msg_id.clone(),
                timeline_epoch: m.timeline_epoch,
                seq_id,
                revoked_at_ms,
            })
        })
        .collect()
}

fn merge_conversations(
    tx: &Transaction<'_>,
    convs: &[ExportedConversation],
) -> Result<usize, BackupTransferError> {
    let mut stmt = tx.prepare_cached(SQL_UPSERT_CONVERSATION_MERGE)?;
    for conv in convs {
        stmt.execute(params![
            conv.id,
            conv.conv_type,
            conv.title,
            conv.avatar_media_id,
            conv.my_role,
            conv.current_epoch,
            conv.server_head_seq,
            conv.last_read_seq_id,
            conv.unread_count,
            conv.muted_until_ms,
            conv.last_message_preview,
            conv.last_message_at_ms,
            conv.updated_at_ms
        ])?;
    }
    Ok(convs.len())
}

fn merge_messages(
    tx: &Transaction<'_>,
    messages: &[ExportedMessage],
) -> Result<(usize, usize), BackupTransferError> {
    let mut inserted = 0_usize;
    let mut deduplicated = 0_usize;
    let mut insert_stmt = tx.prepare_cached(SQL_INSERT_IMPORTED_MESSAGE)?;

    for msg in messages {
        if let Some(existing_rowid) = find_existing_message_rowid(tx, msg)? {
            deduplicated = deduplicated.saturating_add(1);
            if let Some(revoked_at) = msg.revoked_at_ms {
                tx.execute(
                    SQL_APPLY_TOMBSTONE_BY_ROWID,
                    params![revoked_at, existing_rowid],
                )?;
            }
            continue;
        }
        insert_stmt.execute(params![
            msg.server_msg_id,
            msg.client_msg_id,
            msg.conversation_id,
            msg.timeline_epoch,
            msg.seq_id,
            msg.seq_sub_order,
            msg.sender_id,
            msg.msg_type,
            msg.body_text,
            msg.media_id,
            msg.reply_to_msg_id,
            msg.metadata_json,
            msg.send_status,
            msg.edited_at_ms,
            msg.revoked_at_ms,
            msg.created_at_ms
        ])?;
        inserted = inserted.saturating_add(1);
    }
    Ok((inserted, deduplicated))
}

fn find_existing_message_rowid(
    tx: &Transaction<'_>,
    msg: &ExportedMessage,
) -> Result<Option<i64>, BackupTransferError> {
    if let Some(ref srv_id) = msg.server_msg_id
        && let Some(rowid) = tx
            .query_row(SQL_FIND_DUP_BY_SERVER_ID, params![srv_id], |r| r.get(0))
            .optional()?
    {
        return Ok(Some(rowid));
    }
    if msg.seq_sub_order == 0
        && let Some(seq_id) = msg.seq_id
        && let Some(rowid) = tx
            .query_row(
                SQL_FIND_DUP_BY_EPOCH_SEQ,
                params![msg.conversation_id, msg.timeline_epoch, seq_id],
                |r| r.get(0),
            )
            .optional()?
    {
        return Ok(Some(rowid));
    }
    let by_client = tx
        .query_row(
            SQL_FIND_DUP_BY_CLIENT_ID,
            params![msg.conversation_id, msg.client_msg_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(by_client)
}

fn apply_tombstones(
    tx: &Transaction<'_>,
    tombstones: &[ExportedTombstone],
) -> Result<usize, BackupTransferError> {
    let mut stmt = tx.prepare_cached(SQL_APPLY_TOMBSTONE_MATCH)?;
    let mut applied = 0_usize;
    for ts in tombstones {
        let changed = stmt.execute(params![
            ts.revoked_at_ms,
            ts.conversation_id,
            ts.server_msg_id,
            ts.timeline_epoch,
            ts.seq_id
        ])?;
        applied = applied.saturating_add(changed);
    }
    Ok(applied)
}

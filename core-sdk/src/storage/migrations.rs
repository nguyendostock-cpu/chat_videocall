//! Client `SQLite` `PRAGMA user_version` schema migrations (`WP-04`/`WP-33`, `database-design.md` §2.3 & §2.5).

#[path = "migrations_v2.rs"]
mod v2;
#[path = "migrations_v3.rs"]
mod v3;

use rusqlite::{Connection, TransactionBehavior};

use crate::storage::StorageError;

/// Latest Client `SQLite` schema version managed by `PRAGMA user_version` (Sub-Wave 5.1B = `v3`).
pub const CURRENT_SCHEMA_VERSION: u32 = 3;

/// Initial Client `SQLite` DDL (`user_version = 1`), matching `database-design.md` §2.3.
const MIGRATION_V1_SQL: &str = r"
CREATE TABLE IF NOT EXISTS local_meta (
    key    TEXT PRIMARY KEY NOT NULL,
    value  TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS users_cache (
    id               TEXT PRIMARY KEY NOT NULL,
    username         TEXT NOT NULL,
    display_name     TEXT NOT NULL,
    avatar_media_id  TEXT,
    is_blocked       INTEGER NOT NULL DEFAULT 0 CHECK (is_blocked IN (0, 1)),
    updated_at_ms    INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_users_cache_username
    ON users_cache (username COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS conversations (
    id                    TEXT PRIMARY KEY NOT NULL,
    conv_type             TEXT NOT NULL CHECK (conv_type IN ('DIRECT', 'GROUP')),
    title                 TEXT,
    avatar_media_id       TEXT,
    my_role               TEXT NOT NULL DEFAULT 'MEMBER' CHECK (my_role IN ('OWNER', 'ADMIN', 'MEMBER')),
    current_epoch         INTEGER NOT NULL DEFAULT 1,
    server_head_seq       INTEGER NOT NULL DEFAULT 0,
    last_read_seq_id      INTEGER NOT NULL DEFAULT 0,
    unread_count          INTEGER NOT NULL DEFAULT 0,
    muted_until_ms        INTEGER,
    last_message_preview  TEXT,
    last_message_at_ms    INTEGER,
    updated_at_ms         INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_conversations_last_msg
    ON conversations (last_message_at_ms DESC, id);

CREATE TABLE IF NOT EXISTS conversation_members_cache (
    conversation_id  TEXT NOT NULL,
    user_id          TEXT NOT NULL,
    role             TEXT NOT NULL CHECK (role IN ('OWNER', 'ADMIN', 'MEMBER')),
    joined_at_ms     INTEGER NOT NULL,
    PRIMARY KEY (conversation_id, user_id),
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS sync_state (
    conversation_id    TEXT PRIMARY KEY NOT NULL,
    timeline_epoch     INTEGER NOT NULL DEFAULT 1,
    local_last_seq     INTEGER NOT NULL DEFAULT 0,
    gap_fill_from_seq  INTEGER,
    gap_fill_to_seq    INTEGER,
    sync_status        TEXT NOT NULL DEFAULT 'IDLE'
        CHECK (sync_status IN ('IDLE', 'SYNCING_DELTA', 'RECOVERING_GAP', 'RECOVERING_EPOCH')),
    last_synced_at_ms  INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS messages (
    local_rowid      INTEGER PRIMARY KEY AUTOINCREMENT,
    server_msg_id    TEXT,
    client_msg_id    TEXT NOT NULL,
    conversation_id  TEXT NOT NULL,
    timeline_epoch   INTEGER NOT NULL DEFAULT 1,
    seq_id           INTEGER,
    seq_sub_order    INTEGER NOT NULL DEFAULT 0 CHECK (seq_sub_order IN (0, 1)),
    sender_id        TEXT NOT NULL,
    msg_type         TEXT NOT NULL CHECK (
        msg_type IN ('TEXT', 'MEDIA', 'CALL_EVENT', 'SYSTEM_GROUP', 'SYSTEM_SYNC_GAP', 'SYSTEM_EPOCH_RESET')
    ),
    body_text        TEXT,
    media_id         TEXT,
    reply_to_msg_id  TEXT,
    metadata_json    TEXT NOT NULL DEFAULT '{}',
    send_status      TEXT NOT NULL DEFAULT 'SENT' CHECK (
        send_status IN ('SENDING', 'SENT', 'FAILED_RETRYABLE', 'FAILED_NO_PERMISSION', 'FAILED_PAYLOAD_TOO_LARGE')
    ),
    edited_at_ms     INTEGER,
    revoked_at_ms    INTEGER,
    created_at_ms    INTEGER NOT NULL,
    CONSTRAINT chk_messages_marker_seq CHECK (
        (seq_sub_order = 0) OR (seq_sub_order = 1 AND seq_id IS NOT NULL)
    ),
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_messages_conv_epoch_seq
    ON messages (conversation_id, timeline_epoch, seq_id)
    WHERE seq_id IS NOT NULL AND seq_sub_order = 0;

CREATE UNIQUE INDEX IF NOT EXISTS uq_messages_markers
    ON messages (conversation_id, timeline_epoch, seq_id, msg_type)
    WHERE seq_sub_order = 1;

CREATE UNIQUE INDEX IF NOT EXISTS uq_messages_server_msg_id
    ON messages (server_msg_id)
    WHERE server_msg_id IS NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS uq_messages_conv_client_msg
    ON messages (conversation_id, client_msg_id);

CREATE INDEX IF NOT EXISTS idx_messages_timeline_page
    ON messages (conversation_id, timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC)
    WHERE seq_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_messages_pending_outbox
    ON messages (conversation_id, created_at_ms ASC, local_rowid ASC)
    WHERE seq_id IS NULL;

CREATE VIRTUAL TABLE IF NOT EXISTS fts_messages USING fts5(
    body_text,
    content='messages',
    content_rowid='local_rowid',
    tokenize='vi_norm'
);

CREATE TRIGGER IF NOT EXISTS trg_messages_ai AFTER INSERT ON messages
WHEN NEW.body_text IS NOT NULL
 AND NEW.revoked_at_ms IS NULL
 AND NEW.msg_type IN ('TEXT', 'MEDIA')
BEGIN
    INSERT INTO fts_messages(rowid, body_text)
    VALUES (NEW.local_rowid, NEW.body_text);
END;

CREATE TRIGGER IF NOT EXISTS trg_messages_au AFTER UPDATE OF body_text, revoked_at_ms ON messages
BEGIN
    INSERT INTO fts_messages(fts_messages, rowid, body_text)
    SELECT 'delete', OLD.local_rowid, OLD.body_text
    WHERE OLD.body_text IS NOT NULL
      AND OLD.revoked_at_ms IS NULL
      AND OLD.msg_type IN ('TEXT', 'MEDIA');

    INSERT INTO fts_messages(rowid, body_text)
    SELECT NEW.local_rowid, NEW.body_text
    WHERE NEW.body_text IS NOT NULL
      AND NEW.revoked_at_ms IS NULL
      AND NEW.msg_type IN ('TEXT', 'MEDIA');
END;

CREATE TRIGGER IF NOT EXISTS trg_messages_ad AFTER DELETE ON messages
WHEN OLD.body_text IS NOT NULL
 AND OLD.revoked_at_ms IS NULL
 AND OLD.msg_type IN ('TEXT', 'MEDIA')
BEGIN
    INSERT INTO fts_messages(fts_messages, rowid, body_text)
    VALUES ('delete', OLD.local_rowid, OLD.body_text);
END;

CREATE TABLE IF NOT EXISTS outbox_queue (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    client_msg_id     TEXT NOT NULL UNIQUE,
    conversation_id   TEXT NOT NULL,
    payload_type      TEXT NOT NULL CHECK (payload_type IN ('SEND_TEXT', 'SEND_MEDIA', 'EDIT_MSG', 'REVOKE_MSG')),
    payload_blob      BLOB NOT NULL,
    local_file_path   TEXT,
    status            TEXT NOT NULL DEFAULT 'PENDING'
        CHECK (status IN ('PENDING', 'IN_FLIGHT', 'FAILED_PERMANENT')),
    attempt_count     INTEGER NOT NULL DEFAULT 0,
    next_retry_at_ms  INTEGER NOT NULL,
    last_error_code   TEXT,
    created_at_ms     INTEGER NOT NULL,
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_outbox_queue_ready
    ON outbox_queue (next_retry_at_ms ASC, id ASC)
    WHERE status = 'PENDING';

CREATE TABLE IF NOT EXISTS media_cache (
    media_id             TEXT PRIMARY KEY NOT NULL,
    conversation_id      TEXT NOT NULL,
    file_name            TEXT NOT NULL,
    mime_type            TEXT NOT NULL,
    size_bytes           INTEGER NOT NULL,
    width                INTEGER,
    height               INTEGER,
    local_path           TEXT,
    thumbnail_path       TEXT,
    download_status      TEXT NOT NULL DEFAULT 'NOT_DOWNLOADED'
        CHECK (download_status IN ('NOT_DOWNLOADED', 'DOWNLOADING', 'READY', 'EXPIRED')),
    last_accessed_at_ms  INTEGER NOT NULL,
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_media_cache_lru
    ON media_cache (last_accessed_at_ms ASC)
    WHERE download_status = 'READY';
";

/// Reads `PRAGMA user_version` from the given connection.
pub fn current_user_version(conn: &Connection) -> Result<u32, StorageError> {
    let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    Ok(version)
}

/// Applies pending forward-only `SQLite` schema migrations up to [`CURRENT_SCHEMA_VERSION`].
///
/// The `vi_norm` tokenizer must already be registered on `conn`.
pub fn run_migrations(conn: &mut Connection) -> Result<u32, StorageError> {
    let found = current_user_version(conn)?;
    if found > CURRENT_SCHEMA_VERSION {
        return Err(StorageError::SchemaVersionMismatch {
            found,
            supported: CURRENT_SCHEMA_VERSION,
        });
    }
    if found == CURRENT_SCHEMA_VERSION {
        return Ok(found);
    }

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if found < 1 {
        tx.execute_batch(MIGRATION_V1_SQL)?;
        tx.pragma_update(None, "user_version", 1_u32)?;
    }
    if found < 2 {
        tx.execute_batch(v2::MIGRATION_V2_SQL)?;
        tx.pragma_update(None, "user_version", 2_u32)?;
    }
    if found < 3 {
        tx.execute_batch(v3::MIGRATION_V3_SQL)?;
        tx.pragma_update(None, "user_version", 3_u32)?;
    }
    tx.commit()?;

    Ok(CURRENT_SCHEMA_VERSION)
}

#[cfg(test)]
#[path = "migrations_tests.rs"]
mod tests;

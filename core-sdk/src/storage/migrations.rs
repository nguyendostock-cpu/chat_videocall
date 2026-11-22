//! Client `SQLite` `PRAGMA user_version` schema migrations (`WP-04`, `database-design.md` §2.3).

use rusqlite::{Connection, TransactionBehavior};

use crate::storage::StorageError;

/// Latest Client `SQLite` schema version managed by `PRAGMA user_version`.
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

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
        tx.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
    }
    tx.commit()?;

    Ok(CURRENT_SCHEMA_VERSION)
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, params};

    use super::{CURRENT_SCHEMA_VERSION, current_user_version, run_migrations};
    use crate::storage::{StorageError, fts_vi::register_vi_norm_tokenizer};

    fn setup_migrated_conn() -> Connection {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        conn.pragma_update(None, "foreign_keys", "ON")
            .expect("enable foreign keys");
        register_vi_norm_tokenizer(&conn).expect("register vi_norm");
        let ver = run_migrations(&mut conn).expect("run migrations");
        assert_eq!(ver, CURRENT_SCHEMA_VERSION);
        conn
    }

    #[test]
    fn migrations_are_idempotent_and_reject_future_schema_versions() {
        // Arrange
        let mut conn = setup_migrated_conn();

        // Act
        let rerun = run_migrations(&mut conn).expect("idempotent rerun");
        conn.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION + 1)
            .expect("bump version");
        let downgrade = run_migrations(&mut conn);

        // Assert
        assert_eq!(rerun, CURRENT_SCHEMA_VERSION);
        assert_eq!(
            current_user_version(&conn).expect("read version"),
            CURRENT_SCHEMA_VERSION + 1
        );
        assert!(matches!(
            downgrade,
            Err(StorageError::SchemaVersionMismatch { .. })
        ));
    }

    #[test]
    fn chk_messages_marker_seq_rejects_marker_with_null_seq_id() {
        // Arrange
        let conn = setup_migrated_conn();
        conn.execute(
            "INSERT INTO conversations (id, conv_type, updated_at_ms) VALUES ('c1', 'DIRECT', 100)",
            [],
        )
        .expect("insert conversation");

        // Act: seq_sub_order = 1 with seq_id = NULL must violate chk_messages_marker_seq (HRK-G2-02)
        let null_marker = conn.execute(
            "INSERT INTO messages (client_msg_id, conversation_id, timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type, created_at_ms)
             VALUES ('m-bad', 'c1', 1, NULL, 1, 'system', 'SYSTEM_SYNC_GAP', 100)",
            [],
        );

        // Act: seq_sub_order = 1 with concrete seq_id = 0 (SYSTEM_EPOCH_RESET) must succeed
        let valid_marker = conn.execute(
            "INSERT INTO messages (client_msg_id, conversation_id, timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type, created_at_ms)
             VALUES ('m-ok', 'c1', 2, 0, 1, 'system', 'SYSTEM_EPOCH_RESET', 101)",
            [],
        );

        // Assert
        assert!(null_marker.is_err(), "NULL seq_id marker must be rejected");
        assert!(valid_marker.is_ok(), "concrete seq_id marker must succeed");
    }

    #[test]
    fn fts_triggers_index_on_insert_update_and_remove_when_revoked() {
        // Arrange
        let conn = setup_migrated_conn();
        conn.execute(
            "INSERT INTO conversations (id, conv_type, updated_at_ms) VALUES ('c1', 'DIRECT', 100)",
            [],
        )
        .expect("insert conversation");

        // Act: Insert message
        conn.execute(
            "INSERT INTO messages (server_msg_id, client_msg_id, conversation_id, timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type, body_text, created_at_ms)
             VALUES ('s1', 'cl1', 'c1', 1, 1, 0, 'u1', 'TEXT', 'đồng bộ dữ liệu ĐỒNG HỒ', 1000)",
            [],
        )
        .expect("insert message");

        let hits_before: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM fts_messages WHERE fts_messages MATCH '\"dong\"* \"ho\"*'",
                [],
                |r| r.get(0),
            )
            .expect("fts query before revoke");

        // Act: Edit message body
        conn.execute(
            "UPDATE messages SET body_text = 'đồng hồ báo thức', edited_at_ms = 2000 WHERE server_msg_id = 's1'",
            [],
        )
        .expect("edit message");

        let hits_old_term: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM fts_messages WHERE fts_messages MATCH '\"bo\"*'",
                [],
                |r| r.get(0),
            )
            .expect("fts query old term");
        let hits_new_term: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM fts_messages WHERE fts_messages MATCH '\"bao\"* \"thuc\"*'",
                [],
                |r| r.get(0),
            )
            .expect("fts query new term");

        // Act: Revoke message (revoked_at_ms -> non-NULL)
        conn.execute(
            "UPDATE messages SET revoked_at_ms = ?1 WHERE server_msg_id = 's1'",
            params![3000_i64],
        )
        .expect("revoke message");

        let hits_after_revoke: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM fts_messages WHERE fts_messages MATCH '\"dong\"*'",
                [],
                |r| r.get(0),
            )
            .expect("fts query after revoke");

        // Assert
        assert_eq!(hits_before, 1);
        assert_eq!(hits_old_term, 0);
        assert_eq!(hits_new_term, 1);
        assert_eq!(hits_after_revoke, 0);
    }
}

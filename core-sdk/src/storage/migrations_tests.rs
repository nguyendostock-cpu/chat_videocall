//! Unit tests for `SQLite` `PRAGMA user_version` migrations, marker constraints, and `FTS5` triggers.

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

fn count_fts_matches(conn: &Connection, match_expr: &str) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM fts_messages WHERE fts_messages MATCH ?1",
        params![match_expr],
        |row| row.get(0),
    )
    .expect("fts match count")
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

    // Act: Insert, edit, and revoke message
    conn.execute(
        "INSERT INTO messages (server_msg_id, client_msg_id, conversation_id, timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type, body_text, created_at_ms)
         VALUES ('s1', 'cl1', 'c1', 1, 1, 0, 'u1', 'TEXT', 'đồng bộ dữ liệu ĐỒNG HỒ', 1000)",
        [],
    )
    .expect("insert message");
    let hits_before = count_fts_matches(&conn, "\"dong\"* \"ho\"*");

    conn.execute(
        "UPDATE messages SET body_text = 'đồng hồ báo thức', edited_at_ms = 2000 WHERE server_msg_id = 's1'",
        [],
    )
    .expect("edit message");
    let hits_old_term = count_fts_matches(&conn, "\"bo\"*");
    let hits_new_term = count_fts_matches(&conn, "\"bao\"* \"thuc\"*");

    conn.execute(
        "UPDATE messages SET revoked_at_ms = ?1 WHERE server_msg_id = 's1'",
        params![3000_i64],
    )
    .expect("revoke message");
    let hits_after_revoke = count_fts_matches(&conn, "\"dong\"*");

    // Assert
    assert_eq!(hits_before, 1);
    assert_eq!(hits_old_term, 0);
    assert_eq!(hits_new_term, 1);
    assert_eq!(hits_after_revoke, 0);
}

#[test]
fn migration_v2_creates_phase4_tables_and_upgrades_from_v1_preserving_history() {
    // Arrange: build a v1-only database with existing history
    let mut conn = Connection::open_in_memory().expect("open in-memory db");
    conn.pragma_update(None, "foreign_keys", "ON")
        .expect("enable fk");
    register_vi_norm_tokenizer(&conn).expect("register vi_norm");
    conn.execute_batch(super::MIGRATION_V1_SQL)
        .expect("apply v1 sql");
    conn.pragma_update(None, "user_version", 1_u32)
        .expect("set v1");
    conn.execute(
        "INSERT INTO conversations (id, conv_type, updated_at_ms) VALUES ('c-v1', 'DIRECT', 500)",
        [],
    )
    .expect("seed v1 conv");
    conn.execute(
        "INSERT INTO messages (server_msg_id, client_msg_id, conversation_id, timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type, body_text, created_at_ms)
         VALUES ('s-v1', 'cl-v1', 'c-v1', 1, 1, 0, 'u1', 'TEXT', 'Lịch sử GĐ1 giữ nguyên', 501)",
        [],
    )
    .expect("seed v1 msg");

    // Act: run forward-only migration v1 -> v2 and verify idempotent rerun
    let ver_after = run_migrations(&mut conn).expect("migrate v1->v2");
    let ver_rerun = run_migrations(&mut conn).expect("idempotent v2 rerun");

    let required_tables = [
        "e2ee_sessions",
        "e2ee_peer_identities",
        "e2ee_sender_keys",
        "network_heartbeat_profiles",
        "backup_transfer_state",
    ];
    for table in required_tables {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![table],
                |r| r.get(0),
            )
            .expect("check table exists");
        assert_eq!(exists, 1, "missing v2 table {table}");
    }
    let e2ee_state: String = conn
        .query_row(
            "SELECT e2ee_state FROM messages WHERE server_msg_id = 's-v1'",
            [],
            |r| r.get(0),
        )
        .expect("read preserved message v2 column");

    // Assert: forward-only migration advances v1 -> CURRENT_SCHEMA_VERSION (v3)
    assert_eq!(ver_after, CURRENT_SCHEMA_VERSION);
    assert_eq!(ver_rerun, CURRENT_SCHEMA_VERSION);
    assert_eq!(e2ee_state, "PLAINTEXT");
}

fn seed_v2_db_with_media() -> Connection {
    let conn = Connection::open_in_memory().expect("open in-memory db");
    conn.pragma_update(None, "foreign_keys", "ON")
        .expect("enable fk");
    register_vi_norm_tokenizer(&conn).expect("register vi_norm");
    conn.execute_batch(super::MIGRATION_V1_SQL).expect("v1 sql");
    conn.execute_batch(super::v2::MIGRATION_V2_SQL)
        .expect("v2 sql");
    conn.pragma_update(None, "user_version", 2_u32)
        .expect("set v2");
    conn.execute(
        "INSERT INTO conversations (id, conv_type, updated_at_ms) VALUES ('c-v2', 'DIRECT', 100)",
        [],
    )
    .expect("seed conv");
    conn.execute(
        "INSERT INTO media_cache (media_id, conversation_id, file_name, mime_type, size_bytes, local_path, download_status, last_accessed_at_ms)
         VALUES ('m-v2', 'c-v2', 'doc.pdf', 'application/pdf', 2048, '/tmp/doc.pdf', 'READY', 500)",
        [],
    )
    .expect("seed media_cache v2");
    conn
}

#[test]
fn migration_v3_rebuilds_media_cache_with_nullable_conv_id_and_seven_columns() {
    let mut conn = seed_v2_db_with_media();
    assert_eq!(run_migrations(&mut conn).expect("migrate v2->v3"), 3);

    conn.execute(
        "INSERT INTO media_cache (media_id, conversation_id, file_name, mime_type, size_bytes, download_status, last_accessed_at_ms, media_kind, usage_scope, origin_kind)
         VALUES ('m-avatar', NULL, 'avatar.jpg', 'image/jpeg', 4096, 'READY', 600, 'IMAGE', 'AVATAR', 'DOWNLOADED')",
        [],
    )
    .expect("avatar row with NULL conversation_id must pass FK check");

    let row: (Option<String>, String, String, String, i64, i64) = conn
        .query_row(
            "SELECT conversation_id, media_kind, usage_scope, origin_kind, is_encrypted, pinned
             FROM media_cache WHERE media_id = 'm-v2'",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .expect("query migrated row");
    let lru_idx: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_media_cache_lru'",
            [],
            |r| r.get(0),
        )
        .expect("check idx_media_cache_lru");

    assert_eq!(row.0.as_deref(), Some("c-v2"));
    assert_eq!(
        (row.1.as_str(), row.2.as_str(), row.3.as_str()),
        ("FILE", "MESSAGE", "DOWNLOADED")
    );
    assert_eq!((row.4, row.5, lru_idx), (0, 0, 1));
}

#[test]
fn migration_v3_nullifies_orphan_media_cache_conversation_id_under_foreign_keys_on() {
    // Arrange: build a v2 database containing an orphan media_cache row pointing to a missing conversation
    let mut conn = seed_v2_db_with_media();
    conn.pragma_update(None, "foreign_keys", "OFF")
        .expect("disable fk to seed legacy orphan");
    conn.execute(
        "INSERT INTO media_cache (media_id, conversation_id, file_name, mime_type, size_bytes, local_path, download_status, last_accessed_at_ms)
         VALUES ('m-orphan', 'c-deleted-missing', 'orphan.jpg', 'image/jpeg', 1024, '/tmp/orphan.jpg', 'READY', 700)",
        [],
    )
    .expect("seed orphan v2 row");
    conn.pragma_update(None, "foreign_keys", "ON")
        .expect("re-enable fk before v2->v3 migration");

    // Act
    let migrated_ver = run_migrations(&mut conn).expect("v2->v3 migration must succeed with FK ON");

    // Assert
    assert_eq!(migrated_ver, 3);
    let orphan_conv: Option<String> = conn
        .query_row(
            "SELECT conversation_id FROM media_cache WHERE media_id = 'm-orphan'",
            [],
            |r| r.get(0),
        )
        .expect("query orphan row");
    let valid_conv: Option<String> = conn
        .query_row(
            "SELECT conversation_id FROM media_cache WHERE media_id = 'm-v2'",
            [],
            |r| r.get(0),
        )
        .expect("query valid row");
    let fk_violations: i64 = conn
        .prepare("PRAGMA foreign_key_check")
        .expect("prepare fk check")
        .query_map([], |_| Ok(()))
        .expect("query fk check")
        .count()
        .try_into()
        .expect("count fits i64");

    assert_eq!(orphan_conv, None);
    assert_eq!(valid_conv.as_deref(), Some("c-v2"));
    assert_eq!(fk_violations, 0);
}

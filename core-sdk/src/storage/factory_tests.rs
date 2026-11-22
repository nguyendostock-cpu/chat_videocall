//! Unit tests for `DbConnectionFactory` WAL PRAGMAs and read-only hardening.

use rusqlite::Connection;
use tempfile::tempdir;

use super::{DbConfig, DbConnectionFactory, DeviceMemoryProfile};

fn pragma_i64(conn: &Connection, name: &str) -> i64 {
    conn.pragma_query_value(None, name, |row| row.get(0))
        .expect("read pragma")
}

#[test]
fn factory_applies_required_wal_pragmas_on_writer_and_query_only_on_reader() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("nested").join("chat_core.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));

    // Act
    let writer = factory.open_writer().expect("open writer");
    let reader = factory.open_reader().expect("open reader");
    let journal_mode: String = writer
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .expect("journal_mode");
    let write_attempt = reader.execute("INSERT INTO local_meta (key, value) VALUES ('k', 'v')", []);
    let is_plaintext =
        DbConnectionFactory::is_plaintext_sqlite_header(&db_path).expect("header check");

    // Assert
    assert_eq!(journal_mode.to_ascii_lowercase(), "wal");
    assert_eq!(pragma_i64(&writer, "synchronous"), 1); // NORMAL
    assert_eq!(pragma_i64(&writer, "busy_timeout"), 5_000);
    assert_eq!(pragma_i64(&writer, "mmap_size"), 0);
    assert_eq!(pragma_i64(&writer, "foreign_keys"), 1);
    assert_eq!(pragma_i64(&writer, "auto_vacuum"), 2); // INCREMENTAL
    assert_eq!(pragma_i64(&reader, "query_only"), 1);
    assert_eq!(pragma_i64(&reader, "mmap_size"), 0);
    assert!(
        write_attempt.is_err(),
        "read-only reader must reject writes"
    );
    assert!(is_plaintext);
}

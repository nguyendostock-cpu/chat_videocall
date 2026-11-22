//! `DbConnectionFactory` with `SQLite` `WAL` PRAGMAs and GĐ4 `encrypted-db` hook (`WP-04`).

use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::secrets::SecretString;
use crate::storage::{
    LocalStorage, SqliteReadOnlyPool, SqliteWriterHandle, StorageError, WriteBatchConfig, fts_vi,
    migrations,
};

/// Standard 16-byte plaintext `SQLite` 3 database file header (`database-design.md` §2.1).
const SQLITE_PLAINTEXT_HEADER: &[u8; 16] = b"SQLite format 3\0";

/// Default `PRAGMA busy_timeout` in milliseconds (`database-design.md` §2.1).
pub const DEFAULT_BUSY_TIMEOUT_MS: u32 = 5_000;

/// Default number of read-only connections in [`SqliteReadOnlyPool`] (2–4 per `ADR-002`).
pub const DEFAULT_READER_POOL_SIZE: usize = 4;

/// Minimum allowed read-only pool size.
pub const MIN_READER_POOL_SIZE: usize = 1;

/// Maximum allowed read-only pool size.
pub const MAX_READER_POOL_SIZE: usize = 8;

/// Device memory profile governing `SQLite` page cache budget (`database-design.md` §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceMemoryProfile {
    /// Desktop (Windows, macOS, Linux): `-16000` (16 MiB writer cache, 8 MiB reader cache).
    Desktop,
    /// Mobile (Android, iOS): `-8000` (8 MiB writer & reader cache; strict `mmap_size = 0`).
    Mobile,
}

impl DeviceMemoryProfile {
    /// Returns the negative KiB `PRAGMA cache_size` value for the Single-Writer connection.
    #[must_use]
    pub const fn writer_cache_size_kib(self) -> i32 {
        match self {
            Self::Desktop => -16_000,
            Self::Mobile => -8_000,
        }
    }

    /// Returns the negative KiB `PRAGMA cache_size` value for Read-Only Pool connections.
    #[must_use]
    pub const fn reader_cache_size_kib(self) -> i32 {
        let _ = self;
        -8_000
    }
}

/// Configuration for [`DbConnectionFactory`].
#[derive(Clone)]
pub struct DbConfig {
    /// Private sandbox path to `chat_core.db` (never inside iOS App Group!).
    pub db_path: PathBuf,
    /// Memory budget profile (Desktop vs. Mobile).
    pub profile: DeviceMemoryProfile,
    /// `PRAGMA busy_timeout` in milliseconds (default `5000`).
    pub busy_timeout_ms: u32,
    /// Number of read-only connections in [`SqliteReadOnlyPool`] (default `4`).
    pub reader_pool_size: usize,
    /// Single-writer batching configuration.
    pub writer_batch: WriteBatchConfig,
    /// Optional 64-char hex key for GĐ4 `encrypted-db` (`SQLCipher`) `PRAGMA key`.
    pub encryption_key_hex: Option<SecretString>,
}

impl fmt::Debug for DbConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbConfig")
            .field("db_path", &self.db_path)
            .field("profile", &self.profile)
            .field("busy_timeout_ms", &self.busy_timeout_ms)
            .field("reader_pool_size", &self.reader_pool_size)
            .field("writer_batch", &self.writer_batch)
            .field(
                "encryption_key_hex",
                &self.encryption_key_hex.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl DbConfig {
    /// Creates a standard private-sandbox configuration for `db_path`.
    #[must_use]
    pub fn new(db_path: impl Into<PathBuf>, profile: DeviceMemoryProfile) -> Self {
        Self {
            db_path: db_path.into(),
            profile,
            busy_timeout_ms: DEFAULT_BUSY_TIMEOUT_MS,
            reader_pool_size: DEFAULT_READER_POOL_SIZE,
            writer_batch: WriteBatchConfig::default(),
            encryption_key_hex: None,
        }
    }

    /// Sets the number of read-only connections in the internal pool (clamped to `1..=8`).
    #[must_use]
    pub const fn with_reader_pool_size(mut self, size: usize) -> Self {
        self.reader_pool_size = if size < MIN_READER_POOL_SIZE {
            MIN_READER_POOL_SIZE
        } else if size > MAX_READER_POOL_SIZE {
            MAX_READER_POOL_SIZE
        } else {
            size
        };
        self
    }

    /// Sets an optional 64-character hex encryption key for the GĐ4 `encrypted-db` hook.
    #[must_use]
    pub fn with_encryption_key_hex(mut self, key_hex: SecretString) -> Self {
        self.encryption_key_hex = Some(key_hex);
        self
    }
}

/// Sole entry point for opening `SQLite` connections across `core-sdk` (`ADR-002`, `G1-D4`).
///
/// Centralizes `WAL` PRAGMAs, `mmap_size = 0`, `foreign_keys = ON`, `auto_vacuum = INCREMENTAL`,
/// `vi_norm` `FTS5` tokenizer registration, and the GĐ4 `encrypted-db` (`SQLCipher`) hook.
#[derive(Debug, Clone)]
pub struct DbConnectionFactory {
    config: DbConfig,
}

impl DbConnectionFactory {
    /// Creates a new connection factory for the supplied [`DbConfig`].
    #[must_use]
    pub const fn new(config: DbConfig) -> Self {
        Self { config }
    }

    /// Returns the immutable factory configuration.
    #[must_use]
    pub const fn config(&self) -> &DbConfig {
        &self.config
    }

    /// Inspects the first 16 bytes of an existing database file to detect plaintext `SQLite` 3
    /// headers (foundation for the GĐ4 encrypt-in-place `sqlcipher_export` migration, `G1-D4`).
    pub fn is_plaintext_sqlite_header(path: &Path) -> Result<bool, StorageError> {
        if !path.exists() {
            return Ok(false);
        }
        let mut file = File::open(path)?;
        let mut header = [0_u8; 16];
        let bytes_read = file.read(&mut header)?;
        Ok(bytes_read == 16 && &header == SQLITE_PLAINTEXT_HEADER)
    }

    /// Opens and initializes the dedicated Single-Writer connection (`READ_WRITE | CREATE`),
    /// applies required PRAGMAs, registers `vi_norm`, and runs forward-only schema migrations.
    pub fn open_writer(&self) -> Result<Connection, StorageError> {
        if let Some(parent) = self.config.db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(&self.config.db_path, flags)?;

        self.apply_encryption_hook(&conn)?;

        // `auto_vacuum = INCREMENTAL` must precede initial schema creation to take effect on fresh DBs.
        conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", self.config.busy_timeout_ms)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.pragma_update(
            None,
            "cache_size",
            self.config.profile.writer_cache_size_kib(),
        )?;
        conn.pragma_update(None, "mmap_size", 0_i64)?;

        fts_vi::register_vi_norm_tokenizer(&conn)?;
        migrations::run_migrations(&mut conn)?;

        Ok(conn)
    }

    /// Opens a single read-only connection (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`)
    /// hardened with `PRAGMA query_only = ON`, `mmap_size = 0`, and `vi_norm` tokenizer.
    pub fn open_reader(&self) -> Result<Connection, StorageError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&self.config.db_path, flags)?;

        self.apply_encryption_hook(&conn)?;

        conn.pragma_update(None, "query_only", "ON")?;
        conn.pragma_update(None, "busy_timeout", self.config.busy_timeout_ms)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.pragma_update(
            None,
            "cache_size",
            self.config.profile.reader_cache_size_kib(),
        )?;
        conn.pragma_update(None, "mmap_size", 0_i64)?;

        fts_vi::register_vi_norm_tokenizer(&conn)?;

        Ok(conn)
    }

    /// Opens the internal [`SqliteReadOnlyPool`] (2–4 read-only connections, zero `r2d2`).
    pub fn open_reader_pool(&self) -> Result<SqliteReadOnlyPool, StorageError> {
        SqliteReadOnlyPool::open(self, self.config.reader_pool_size)
    }

    /// Opens the full local storage engine: initializes the writer + schema migrations first,
    /// then spawns the Single-Writer OS thread and opens [`SqliteReadOnlyPool`].
    pub fn open_storage(&self) -> Result<LocalStorage, StorageError> {
        let writer_conn = self.open_writer()?;
        let writer = SqliteWriterHandle::spawn(writer_conn, self.config.writer_batch)?;
        let reader = self.open_reader_pool()?;
        Ok(LocalStorage::new(writer, reader))
    }

    /// Phase 4 `SQLCipher` hook (`G1-D4`): executes `PRAGMA key` before any other PRAGMA when
    /// Cargo feature `encrypted-db` is enabled and a 64-hex-char (32-byte) key is provided.
    #[cfg(feature = "encrypted-db")]
    fn apply_encryption_hook(&self, conn: &Connection) -> Result<(), StorageError> {
        if let Some(ref key_hex) = self.config.encryption_key_hex {
            let raw = key_hex.expose();
            if raw.len() != 64 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(StorageError::InvalidInput(
                    "encrypted-db key must be exactly 64 hex characters (32 bytes)".to_owned(),
                ));
            }
            let pragma_sql = format!(
                "PRAGMA key = \"x'{raw}'\"; PRAGMA cipher_page_size = 4096; PRAGMA kdf_iter = 256000;"
            );
            conn.execute_batch(&pragma_sql)?;
        }
        Ok(())
    }

    /// No-op in Phase 1–3 when `encrypted-db` feature is disabled (`G1-D4`).
    #[cfg(not(feature = "encrypted-db"))]
    #[allow(clippy::unnecessary_wraps, clippy::unused_self)]
    fn apply_encryption_hook(&self, _conn: &Connection) -> Result<(), StorageError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::{DbConfig, DbConnectionFactory, DeviceMemoryProfile};

    #[test]
    fn factory_applies_required_wal_pragmas_on_writer_and_query_only_on_reader() {
        // Arrange
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("nested").join("chat_core.db");
        let factory =
            DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));

        // Act
        let writer = factory.open_writer().expect("open writer");
        let reader = factory.open_reader().expect("open reader");

        let journal_mode: String = writer
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .expect("journal_mode");
        let synchronous: i64 = writer
            .pragma_query_value(None, "synchronous", |r| r.get(0))
            .expect("synchronous");
        let busy_timeout: i64 = writer
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))
            .expect("busy_timeout");
        let mmap_size: i64 = writer
            .pragma_query_value(None, "mmap_size", |r| r.get(0))
            .expect("mmap_size");
        let foreign_keys: i64 = writer
            .pragma_query_value(None, "foreign_keys", |r| r.get(0))
            .expect("foreign_keys");
        let auto_vacuum: i64 = writer
            .pragma_query_value(None, "auto_vacuum", |r| r.get(0))
            .expect("auto_vacuum");

        let reader_query_only: i64 = reader
            .pragma_query_value(None, "query_only", |r| r.get(0))
            .expect("query_only");
        let reader_mmap: i64 = reader
            .pragma_query_value(None, "mmap_size", |r| r.get(0))
            .expect("reader mmap_size");
        let write_attempt =
            reader.execute("INSERT INTO local_meta (key, value) VALUES ('k', 'v')", []);
        let is_plaintext =
            DbConnectionFactory::is_plaintext_sqlite_header(&db_path).expect("header check");

        // Assert
        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");
        assert_eq!(synchronous, 1); // NORMAL
        assert_eq!(busy_timeout, 5_000);
        assert_eq!(mmap_size, 0);
        assert_eq!(foreign_keys, 1);
        assert_eq!(auto_vacuum, 2); // INCREMENTAL
        assert_eq!(reader_query_only, 1);
        assert_eq!(reader_mmap, 0);
        assert!(
            write_attempt.is_err(),
            "read-only reader must reject writes"
        );
        assert!(is_plaintext);
    }
}

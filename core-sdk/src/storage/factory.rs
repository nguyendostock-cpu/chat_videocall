//! `DbConnectionFactory` with `SQLite` `WAL` PRAGMAs, Pure-Rust Encrypting VFS (`ADR-010`),
//! and automatic Encrypt-in-Place migration (`WP-04`, `WP-33`, `US-032`).

use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::secrets::SecretString;
use crate::storage::encrypt_migration::encrypt_plaintext_db_in_place;
use crate::storage::encrypted_vfs::{
    ENCRYPTED_VFS_NAME, ENCRYPTED_VFS_PAGE_SIZE, ensure_encrypted_vfs_registered,
};
use crate::storage::vfs_crypto::{
    MasterDbKey, ensure_keymeta, keymeta_path_for, register_db_key, verify_keymeta,
};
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
    /// Optional 64-char hex key for Phase 4 Pure-Rust Encrypting VFS (`chat_chacha20_vfs`).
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

    /// Sets an optional 64-character hex encryption key for Pure-Rust Encrypting VFS (`ADR-010`).
    #[must_use]
    pub fn with_encryption_key_hex(mut self, key_hex: SecretString) -> Self {
        self.encryption_key_hex = Some(key_hex);
        self
    }
}

/// Sole entry point for opening `SQLite` connections across `core-sdk` (`ADR-002`, `ADR-010`).
///
/// Centralizes `WAL` PRAGMAs, `mmap_size = 0`, `foreign_keys = ON`, `auto_vacuum = INCREMENTAL`,
/// `vi_norm` `FTS5` tokenizer registration, Pure-Rust `chat_chacha20_vfs`, and Encrypt-in-Place.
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
    /// headers (`SQLite format 3\0`).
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
    /// running automatic Encrypt-in-Place migration if `encryption_key_hex` is set on a legacy
    /// plaintext DB, then applies required PRAGMAs, registers `vi_norm`, and runs migrations (`v2`).
    pub fn open_writer(&self) -> Result<Connection, StorageError> {
        if let Some(parent) = self.config.db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = self.open_connection_with_vfs(flags, true)?;

        // `page_size` and `auto_vacuum` must precede initial schema creation on fresh databases.
        let page_size_i64 = i64::try_from(ENCRYPTED_VFS_PAGE_SIZE).unwrap_or(4096);
        conn.pragma_update(None, "page_size", page_size_i64)?;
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

        // Verify SQLite can actually parse page 1 (catches corrupted ciphertext even if .keymeta matches).
        let _: i64 = conn
            .query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get(0))
            .map_err(|err| {
                if self.config.encryption_key_hex.is_some() {
                    StorageError::Encryption(format!("failed to decrypt database schema: {err}"))
                } else {
                    StorageError::Sqlite(err)
                }
            })?;

        fts_vi::register_vi_norm_tokenizer(&conn)?;
        migrations::run_migrations(&mut conn)?;

        Ok(conn)
    }

    /// Opens a single read-only connection (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`)
    /// hardened with `PRAGMA query_only = ON`, `mmap_size = 0`, and `vi_norm` tokenizer.
    pub fn open_reader(&self) -> Result<Connection, StorageError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = self.open_connection_with_vfs(flags, false)?;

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

    fn open_connection_with_vfs(
        &self,
        flags: OpenFlags,
        allow_migration_or_init: bool,
    ) -> Result<Connection, StorageError> {
        if let Some(ref key_hex) = self.config.encryption_key_hex {
            let master_key = MasterDbKey::from_hex(key_hex.expose())?;
            ensure_encrypted_vfs_registered()?;

            if allow_migration_or_init
                && Self::is_plaintext_sqlite_header(&self.config.db_path)?
                && !keymeta_path_for(&self.config.db_path).exists()
            {
                encrypt_plaintext_db_in_place(&self.config.db_path, &master_key)?;
            }

            let salt = if allow_migration_or_init {
                ensure_keymeta(&self.config.db_path, &master_key)?
            } else {
                verify_keymeta(&self.config.db_path, &master_key)?
            };
            register_db_key(&self.config.db_path, &master_key, &salt)?;
            return Ok(Connection::open_with_flags_and_vfs(
                &self.config.db_path,
                flags,
                ENCRYPTED_VFS_NAME,
            )?);
        }

        self.reject_if_encrypted_without_key()?;
        Ok(Connection::open_with_flags(&self.config.db_path, flags)?)
    }

    fn reject_if_encrypted_without_key(&self) -> Result<(), StorageError> {
        if keymeta_path_for(&self.config.db_path).exists() {
            return Err(StorageError::Encryption(
                "database is encrypted (.keymeta present); encryption_key_hex is required"
                    .to_owned(),
            ));
        }
        if self.config.db_path.exists() {
            let len = fs::metadata(&self.config.db_path)?.len();
            if len >= 16 && !Self::is_plaintext_sqlite_header(&self.config.db_path)? {
                return Err(StorageError::Encryption(
                    "database file does not have a plaintext SQLite header; encryption key required"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "factory_tests.rs"]
mod tests;

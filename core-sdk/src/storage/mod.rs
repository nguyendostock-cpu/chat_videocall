//! Local-First `SQLite` storage engine (`WAL`, `SqliteReadOnlyPool`, `FTS5` `vi_norm`).

use std::fmt;

use thiserror::Error;

pub mod encrypt_migration;
pub mod encrypted_vfs;
pub mod factory;
pub mod fts_vi;
pub mod low_disk;
pub mod migrations;
pub mod preview;
pub mod preview_backfill;
pub mod reader;
pub mod sandbox_fs;
pub mod staging_guard;
pub mod storage_breakdown;
pub mod storage_cleanup;
pub mod vfs_crypto;
pub mod vfs_keymeta;
pub mod writer;

pub use encrypted_vfs::{
    ENCRYPTED_VFS_NAME, ENCRYPTED_VFS_PAGE_SIZE, KEYMETA_EXTENSION, KEYMETA_MAGIC, KEYMETA_VERSION,
    ensure_encrypted_vfs_registered,
};
pub use factory::{DbConfig, DbConnectionFactory, DeviceMemoryProfile};
pub use fts_vi::{normalize_vi_text, register_vi_norm_tokenizer, sanitize_fts5_query};
pub use low_disk::{
    DEFAULT_EVICTION_TARGET_FREE_BYTES, LOW_DISK_THRESHOLD_BYTES, LowDiskPolicy, LowDiskWarning,
    LruMediaCandidate, RECOVERABLE_CLOCK_SKEW_BUFFER_MS, evict_lru_media_if_low_disk,
    is_recoverable_under_14d, plan_lru_eviction,
};
pub use migrations::{CURRENT_SCHEMA_VERSION, run_migrations};
pub use preview::{
    MAX_PREVIEW_CHARS, MAX_STRUCTURED_TAIL_CHARS, PREVIEW_SENTINEL, PreviewInput,
    classify_media_kind, encode_message_preview, heal_orphan_legacy_preview, looks_like_raw_uuid,
    sanitize_single_line,
};
pub use preview_backfill::{
    CURRENT_PREVIEW_FORMAT_VERSION, KEY_PREVIEW_FORMAT_VERSION, PreviewCandidateRow,
    encode_candidate_preview, heal_legacy_previews_if_needed, read_current_user_id_in_tx,
    recompute_all_conversation_previews_in_tx, recompute_conversation_preview_in_tx,
    select_latest_preview_candidate,
};
pub use reader::SqliteReadOnlyPool;
pub use sandbox_fs::{is_path_inside_sandbox, normalize_verbatim_path, safe_remove_sandboxed_file};
pub use staging_guard::{is_symlink_or_reparse, validate_staging_dir};
pub use vfs_crypto::{KEYMETA_SALT_LEN, MasterDbKey, keymeta_path_for, read_keymeta_salt};
pub use writer::{SqliteWriterHandle, WriteBatchConfig};

/// Unified error type for the `core-sdk` local `SQLite` storage engine.
#[derive(Debug, Error)]
pub enum StorageError {
    /// Underlying `SQLite` error from `rusqlite`.
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// Filesystem I/O error while preparing the database directory or header inspection.
    #[error("storage io error: {0}")]
    Io(#[from] std::io::Error),

    /// Invalid configuration or input parameter.
    #[error("invalid storage input: {0}")]
    InvalidInput(String),

    /// Database schema `PRAGMA user_version` is newer than supported by this binary.
    #[error("unsupported schema version {found} (max supported {supported})")]
    SchemaVersionMismatch { found: u32, supported: u32 },

    /// Failed to register custom `FTS5` tokenizer `vi_norm`.
    #[error("fts5 tokenizer registration failed: {0}")]
    TokenizerInit(String),

    /// Single-writer background OS thread has stopped or its bounded channel closed.
    #[error("sqlite writer channel closed")]
    WriterClosed,

    /// Read-only pool semaphore closed or blocking task panicked/cancelled.
    #[error("sqlite reader pool error: {0}")]
    Pool(String),

    /// Database encryption, `.keymeta` authentication, or encrypt-in-place migration error.
    #[error("storage encryption error: {0}")]
    Encryption(String),
}

/// Direction for keyset timeline pagination on `idx_messages_timeline_page`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageDirection {
    /// Load older messages strictly before the anchor cursor.
    Older,
    /// Load newer messages strictly after the anchor cursor.
    Newer,
}

/// Composite keyset cursor matching `idx_messages_timeline_page`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimelineCursor {
    pub timeline_epoch: i64,
    pub seq_id: i64,
    pub seq_sub_order: i64,
    pub local_rowid: i64,
}

/// Row from `users_cache`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserCacheRecord {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub avatar_media_id: Option<String>,
    pub is_blocked: bool,
    pub updated_at_ms: i64,
}

/// Row from `conversations`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationRow {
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

/// Row from `conversation_members_cache`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationMemberRow {
    pub conversation_id: String,
    pub user_id: String,
    pub role: String,
    pub joined_at_ms: i64,
}

/// Row from `sync_state`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStateRow {
    pub conversation_id: String,
    pub timeline_epoch: i64,
    pub local_last_seq: i64,
    pub gap_fill_from_seq: Option<i64>,
    pub gap_fill_to_seq: Option<i64>,
    pub sync_status: String,
    pub last_synced_at_ms: i64,
}

/// Input record for inserting/upserting a row into `messages`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMessageRecord {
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

/// Persisted row from `messages`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRow {
    pub local_rowid: i64,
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

impl MessageRow {
    /// Builds a keyset pagination cursor if this message has a server-assigned `seq_id`.
    #[must_use]
    pub const fn cursor(&self) -> Option<TimelineCursor> {
        match self.seq_id {
            Some(seq_id) => Some(TimelineCursor {
                timeline_epoch: self.timeline_epoch,
                seq_id,
                seq_sub_order: self.seq_sub_order,
                local_rowid: self.local_rowid,
            }),
            None => None,
        }
    }
}

/// Row from `outbox_queue`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxItemRow {
    pub id: i64,
    pub client_msg_id: String,
    pub conversation_id: String,
    pub payload_type: String,
    pub payload_blob: Vec<u8>,
    pub local_file_path: Option<String>,
    pub status: String,
    pub attempt_count: i64,
    pub next_retry_at_ms: i64,
    pub last_error_code: Option<String>,
    pub created_at_ms: i64,
}

/// Input record for enqueueing an operation into `outbox_queue`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOutboxItem {
    pub client_msg_id: String,
    pub conversation_id: String,
    pub payload_type: String,
    pub payload_blob: Vec<u8>,
    pub local_file_path: Option<String>,
    pub next_retry_at_ms: i64,
    pub created_at_ms: i64,
}

/// Row from `media_cache` (`SQLite` `v3`, Sub-Wave 5.1B).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaCacheRow {
    pub media_id: String,
    pub conversation_id: Option<String>,
    pub file_name: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub local_path: Option<String>,
    pub thumbnail_path: Option<String>,
    pub download_status: String,
    pub last_accessed_at_ms: i64,
    pub media_kind: String,
    pub usage_scope: String,
    pub origin_kind: String,
    pub expires_at_ms: Option<i64>,
    pub sha256_hex: Option<String>,
    pub is_encrypted: bool,
    pub pinned: bool,
}

impl Default for MediaCacheRow {
    fn default() -> Self {
        Self {
            media_id: String::new(),
            conversation_id: None,
            file_name: String::new(),
            mime_type: "application/octet-stream".to_owned(),
            size_bytes: 0,
            width: None,
            height: None,
            local_path: None,
            thumbnail_path: None,
            download_status: "NOT_DOWNLOADED".to_owned(),
            last_accessed_at_ms: 0,
            media_kind: "FILE".to_owned(),
            usage_scope: "MESSAGE".to_owned(),
            origin_kind: "DOWNLOADED".to_owned(),
            expires_at_ms: None,
            sha256_hex: None,
            is_encrypted: false,
            pinned: false,
        }
    }
}

/// Search match returned by `FTS5` `vi_norm` full-text search.
#[derive(Debug, Clone, PartialEq)]
pub struct FtsSearchHit {
    pub local_rowid: i64,
    pub server_msg_id: Option<String>,
    pub conversation_id: String,
    pub timeline_epoch: i64,
    pub seq_id: Option<i64>,
    pub sender_id: String,
    pub snippet_html: String,
    pub rank: f64,
    pub created_at_ms: i64,
}

/// Statistics returned by `PRAGMA wal_checkpoint(...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalCheckpointStats {
    pub busy: i32,
    pub log_pages: i32,
    pub checkpointed_pages: i32,
}

/// Statistics returned by idle maintenance (`wal_checkpoint(TRUNCATE)` + `incremental_vacuum`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaintenanceStats {
    pub checkpoint: WalCheckpointStats,
    pub vacuum_pages_requested: u32,
}

/// Statistics returned by a single non-blocking `PRAGMA incremental_vacuum(N)` step (`MED-W51-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncrementalVacuumStepStats {
    pub checkpoint: WalCheckpointStats,
    pub freelist_count_before: u64,
    pub freelist_count_after: u64,
    pub pages_requested: u32,
}

/// Combined local storage engine handle pairing the Single-Writer OS thread with `SqliteReadOnlyPool`.
#[derive(Clone)]
pub struct LocalStorage {
    writer: SqliteWriterHandle,
    reader: SqliteReadOnlyPool,
}

impl fmt::Debug for LocalStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalStorage")
            .field("writer", &self.writer)
            .field("reader", &self.reader)
            .finish()
    }
}

impl LocalStorage {
    /// Creates a `LocalStorage` handle from initialized writer and reader components.
    #[must_use]
    pub const fn new(writer: SqliteWriterHandle, reader: SqliteReadOnlyPool) -> Self {
        Self { writer, reader }
    }

    /// Returns a reference to the Single-Writer OS thread handle.
    #[must_use]
    pub const fn writer(&self) -> &SqliteWriterHandle {
        &self.writer
    }

    /// Returns a reference to the internal `SqliteReadOnlyPool`.
    #[must_use]
    pub const fn reader(&self) -> &SqliteReadOnlyPool {
        &self.reader
    }
}

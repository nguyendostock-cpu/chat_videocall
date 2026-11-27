//! Command types and batching configuration for the Single-Writer `SQLite` OS thread.

use std::sync::mpsc as std_mpsc;

use tokio::sync::oneshot;

use crate::storage::{
    ConversationMemberRow, ConversationRow, IncrementalVacuumStepStats, MaintenanceStats,
    MediaCacheRow, NewMessageRecord, NewOutboxItem, StorageError, SyncStateRow, UserCacheRecord,
    WalCheckpointStats,
};

/// Default bounded channel depth for commands queued to the Single-Writer OS thread.
pub const DEFAULT_WRITER_QUEUE_CAPACITY: usize = 256;

/// Default rows committed per `BEGIN IMMEDIATE` transaction (within `500..=1_000` per `ADR-002`).
pub const DEFAULT_BATCH_CHUNK_SIZE: usize = 500;

/// Minimum rows per batch chunk.
pub const MIN_BATCH_CHUNK_SIZE: usize = 1;

/// Maximum rows per `BEGIN IMMEDIATE` transaction (`ADR-002`).
pub const MAX_BATCH_CHUNK_SIZE: usize = 1_000;

/// Default pages reclaimed per `PRAGMA incremental_vacuum(N)` during idle maintenance.
pub const DEFAULT_INCREMENTAL_VACUUM_PAGES: u32 = 200;

/// Default write count between automatic `PRAGMA wal_checkpoint(PASSIVE)` runs.
pub const DEFAULT_AUTO_CHECKPOINT_WRITES: usize = 1_000;

/// Details returned when a pending outbox item is atomically cancelled before WS ACK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelledOutboxItem {
    pub conversation_id: String,
    pub local_file_path: Option<String>,
    pub media_cache_local_path: Option<String>,
    pub media_cache_thumbnail_path: Option<String>,
}

/// Configuration for the Single-Writer OS thread batching and WAL maintenance cadence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteBatchConfig {
    /// Bounded `mpsc` command channel capacity (never unbounded!).
    pub queue_capacity: usize,
    /// Number of message rows per `BEGIN IMMEDIATE` transaction (`500..=1_000`).
    pub batch_chunk_size: usize,
    /// Number of written rows before triggering an automatic `wal_checkpoint(PASSIVE)`.
    pub auto_checkpoint_writes: usize,
}

impl Default for WriteBatchConfig {
    fn default() -> Self {
        Self {
            queue_capacity: DEFAULT_WRITER_QUEUE_CAPACITY,
            batch_chunk_size: DEFAULT_BATCH_CHUNK_SIZE,
            auto_checkpoint_writes: DEFAULT_AUTO_CHECKPOINT_WRITES,
        }
    }
}

impl WriteBatchConfig {
    /// Normalizes the batch chunk size into `[MIN_BATCH_CHUNK_SIZE, MAX_BATCH_CHUNK_SIZE]`.
    #[must_use]
    pub const fn normalized_chunk_size(self) -> usize {
        if self.batch_chunk_size < MIN_BATCH_CHUNK_SIZE {
            MIN_BATCH_CHUNK_SIZE
        } else if self.batch_chunk_size > MAX_BATCH_CHUNK_SIZE {
            MAX_BATCH_CHUNK_SIZE
        } else {
            self.batch_chunk_size
        }
    }
}

/// Internal commands dispatched across the bounded `mpsc` queue to the Single-Writer OS thread.
pub(super) enum WriteCommand {
    SetLocalMeta {
        key: String,
        value: String,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    DeleteLocalMeta {
        key: String,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    UpsertUserCache {
        user: UserCacheRecord,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    UpsertConversation {
        conv: ConversationRow,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    DeleteConversation {
        conversation_id: String,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    UpsertConversationMember {
        member: ConversationMemberRow,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    RemoveConversationMember {
        conversation_id: String,
        user_id: String,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    UpsertSyncState {
        state: SyncStateRow,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    InsertMessage {
        msg: Box<NewMessageRecord>,
        reply: oneshot::Sender<Result<i64, StorageError>>,
    },
    UpsertMessagesBatch {
        messages: Vec<NewMessageRecord>,
        reply: oneshot::Sender<Result<usize, StorageError>>,
    },
    AckOptimisticMessage {
        conversation_id: String,
        client_msg_id: String,
        server_msg_id: String,
        timeline_epoch: i64,
        seq_id: i64,
        reply: oneshot::Sender<Result<bool, StorageError>>,
    },
    EditMessage {
        conversation_id: String,
        server_msg_id: String,
        new_body_text: Option<String>,
        edited_at_ms: i64,
        new_metadata_json: Option<String>,
        reply: oneshot::Sender<Result<bool, StorageError>>,
    },
    RevokeMessage {
        conversation_id: String,
        server_msg_id: String,
        revoked_at_ms: i64,
        reply: oneshot::Sender<Result<bool, StorageError>>,
    },
    InsertTimelineMarker {
        marker: Box<NewMessageRecord>,
        reply: oneshot::Sender<Result<bool, StorageError>>,
    },
    EnqueueOutbox {
        item: Box<NewOutboxItem>,
        reply: oneshot::Sender<Result<i64, StorageError>>,
    },
    UpdateOutboxState {
        client_msg_id: String,
        status: String,
        attempt_count: i64,
        next_retry_at_ms: i64,
        last_error_code: Option<String>,
        reply: oneshot::Sender<Result<bool, StorageError>>,
    },
    DeleteOutboxItem {
        client_msg_id: String,
        reply: oneshot::Sender<Result<bool, StorageError>>,
    },
    BindUploadedMediaToOutbox {
        conversation_id: String,
        client_msg_id: String,
        media_id: String,
        metadata_json: String,
        payload_blob: Vec<u8>,
        reply: oneshot::Sender<Result<bool, StorageError>>,
    },
    CancelPendingOutboxMessage {
        client_msg_id: String,
        current_user_id: Option<String>,
        payload_type_filter: Option<String>,
        reply: oneshot::Sender<Result<Option<CancelledOutboxItem>, StorageError>>,
    },
    CancelPendingOutboxMessageSync {
        client_msg_id: String,
        current_user_id: Option<String>,
        payload_type_filter: Option<String>,
        reply: std_mpsc::SyncSender<Result<Option<CancelledOutboxItem>, StorageError>>,
    },
    UpsertMediaCache {
        media: Box<MediaCacheRow>,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    EvictMediaCacheEntries {
        media_ids: Vec<String>,
        reply: oneshot::Sender<Result<usize, StorageError>>,
    },
    DeleteMediaCacheEntry {
        media_id: String,
        reply: oneshot::Sender<Result<bool, StorageError>>,
    },
    CheckpointPassive {
        reply: oneshot::Sender<Result<WalCheckpointStats, StorageError>>,
    },
    RunIdleMaintenance {
        vacuum_pages: u32,
        reply: oneshot::Sender<Result<MaintenanceStats, StorageError>>,
    },
    RunIncrementalVacuumStep {
        pages: u32,
        run_checkpoint: bool,
        reply: oneshot::Sender<Result<IncrementalVacuumStepStats, StorageError>>,
    },
    HealLegacyConversationPreviews {
        current_user_id: Option<String>,
        reply: oneshot::Sender<Result<usize, StorageError>>,
    },
    RefreshConversationPreview {
        conversation_id: String,
        current_user_id: Option<String>,
        reply: oneshot::Sender<Result<Option<String>, StorageError>>,
    },
    Shutdown {
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
}

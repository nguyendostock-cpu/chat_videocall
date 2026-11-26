//! Dedicated Single-Writer OS thread with bounded `mpsc` and batched `BEGIN IMMEDIATE`
//! transactions (`WP-04`, `ADR-002`, `database-design.md` §2.4).

mod commands;
mod conversations_sql;
mod maintenance_ops;
mod messages_sql;
mod worker;

use std::fmt;
use std::thread;

use rusqlite::Connection;
use tokio::sync::{mpsc, oneshot};

use crate::storage::{
    ConversationMemberRow, ConversationRow, IncrementalVacuumStepStats, MaintenanceStats,
    MediaCacheRow, NewMessageRecord, NewOutboxItem, StorageError, SyncStateRow, UserCacheRecord,
    WalCheckpointStats,
};

pub use commands::{
    DEFAULT_AUTO_CHECKPOINT_WRITES, DEFAULT_BATCH_CHUNK_SIZE, DEFAULT_INCREMENTAL_VACUUM_PAGES,
    DEFAULT_WRITER_QUEUE_CAPACITY, MAX_BATCH_CHUNK_SIZE, MIN_BATCH_CHUNK_SIZE, WriteBatchConfig,
};

use commands::WriteCommand;
use worker::writer_thread_loop;

/// Async handle to the dedicated Single-Writer `SQLite` OS thread (`ADR-002`).
#[derive(Clone)]
pub struct SqliteWriterHandle {
    tx: mpsc::Sender<WriteCommand>,
    config: WriteBatchConfig,
}

impl fmt::Debug for SqliteWriterHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteWriterHandle")
            .field("config", &self.config)
            .field("is_closed", &self.tx.is_closed())
            .finish()
    }
}

impl SqliteWriterHandle {
    /// Spawns the dedicated Single-Writer OS thread owning `conn`.
    pub fn spawn(conn: Connection, config: WriteBatchConfig) -> Result<Self, StorageError> {
        let capacity = config.queue_capacity.max(1);
        let (tx, rx) = mpsc::channel::<WriteCommand>(capacity);

        thread::Builder::new()
            .name("core-sdk-sqlite-writer".to_owned())
            .spawn(move || writer_thread_loop(conn, rx, config))?;

        Ok(Self { tx, config })
    }

    /// Sets or updates a key-value entry in `local_meta`.
    pub async fn set_local_meta(
        &self,
        key: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<(), StorageError> {
        let (key, value) = (key.into(), value.into());
        self.call(|reply| WriteCommand::SetLocalMeta { key, value, reply })
            .await
    }

    /// Deletes a key-value entry from `local_meta` (idempotent if key is absent).
    pub async fn delete_local_meta(&self, key: impl Into<String>) -> Result<(), StorageError> {
        let key = key.into();
        self.call(|reply| WriteCommand::DeleteLocalMeta { key, reply })
            .await
    }

    /// Upserts a user profile into `users_cache`.
    pub async fn upsert_user_cache(&self, user: UserCacheRecord) -> Result<(), StorageError> {
        self.call(|reply| WriteCommand::UpsertUserCache { user, reply })
            .await
    }

    /// Upserts a conversation summary row into `conversations`.
    pub async fn upsert_conversation(&self, conv: ConversationRow) -> Result<(), StorageError> {
        self.call(|reply| WriteCommand::UpsertConversation { conv, reply })
            .await
    }

    /// Deletes a conversation (cascading members, sync state, messages, outbox, media cache).
    pub async fn delete_conversation(
        &self,
        conversation_id: impl Into<String>,
    ) -> Result<(), StorageError> {
        let conversation_id = conversation_id.into();
        self.call(|reply| WriteCommand::DeleteConversation {
            conversation_id,
            reply,
        })
        .await
    }

    /// Upserts a member into `conversation_members_cache`.
    pub async fn upsert_conversation_member(
        &self,
        member: ConversationMemberRow,
    ) -> Result<(), StorageError> {
        self.call(|reply| WriteCommand::UpsertConversationMember { member, reply })
            .await
    }

    /// Removes a member from `conversation_members_cache`.
    pub async fn remove_conversation_member(
        &self,
        conversation_id: impl Into<String>,
        user_id: impl Into<String>,
    ) -> Result<(), StorageError> {
        let (conversation_id, user_id) = (conversation_id.into(), user_id.into());
        self.call(|reply| WriteCommand::RemoveConversationMember {
            conversation_id,
            user_id,
            reply,
        })
        .await
    }

    /// Upserts per-conversation synchronization cursors into `sync_state`.
    pub async fn upsert_sync_state(&self, state: SyncStateRow) -> Result<(), StorageError> {
        self.call(|reply| WriteCommand::UpsertSyncState { state, reply })
            .await
    }

    /// Inserts a single message inside a `BEGIN IMMEDIATE` transaction, returning `local_rowid`.
    pub async fn insert_message(&self, msg: NewMessageRecord) -> Result<i64, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::InsertMessage {
            msg: Box::new(msg),
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Inserts or upserts a batch of messages chunked into `500..=1_000` rows per `BEGIN IMMEDIATE`
    /// transaction, returning the total number of rows processed.
    pub async fn upsert_messages_batch(
        &self,
        messages: Vec<NewMessageRecord>,
    ) -> Result<usize, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::UpsertMessagesBatch { messages, reply })
            .await?;
        recv_reply(rx).await
    }

    /// Transitions a locally created optimistic message to `SENT` once the server assigns
    /// `(server_msg_id, timeline_epoch, seq_id)`.
    pub async fn ack_optimistic_message(
        &self,
        conversation_id: impl Into<String>,
        client_msg_id: impl Into<String>,
        server_msg_id: impl Into<String>,
        timeline_epoch: i64,
        seq_id: i64,
    ) -> Result<bool, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::AckOptimisticMessage {
            conversation_id: conversation_id.into(),
            client_msg_id: client_msg_id.into(),
            server_msg_id: server_msg_id.into(),
            timeline_epoch,
            seq_id,
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Updates a message body, `edited_at_ms`, and optional `metadata_json`, triggering
    /// `trg_messages_au` to refresh or clear `FTS5`.
    pub async fn edit_message(
        &self,
        conversation_id: impl Into<String>,
        server_msg_id: impl Into<String>,
        new_body_text: Option<String>,
        edited_at_ms: i64,
        new_metadata_json: Option<String>,
    ) -> Result<bool, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::EditMessage {
            conversation_id: conversation_id.into(),
            server_msg_id: server_msg_id.into(),
            new_body_text,
            edited_at_ms,
            new_metadata_json,
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Marks a message revoked (`revoked_at_ms` non-NULL), triggering `trg_messages_au` to remove
    /// it from `fts_messages`.
    pub async fn revoke_message(
        &self,
        conversation_id: impl Into<String>,
        server_msg_id: impl Into<String>,
        revoked_at_ms: i64,
    ) -> Result<bool, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::RevokeMessage {
            conversation_id: conversation_id.into(),
            server_msg_id: server_msg_id.into(),
            revoked_at_ms,
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Idempotently inserts a timeline marker (`SYSTEM_SYNC_GAP` or `SYSTEM_EPOCH_RESET`).
    ///
    /// Returns `Ok(true)` if inserted, `Ok(false)` if already present (`uq_messages_markers`),
    /// or `Err` if `chk_messages_marker_seq` (`seq_id IS NOT NULL` for `seq_sub_order = 1`) fails.
    pub async fn insert_timeline_marker(
        &self,
        marker: NewMessageRecord,
    ) -> Result<bool, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::InsertTimelineMarker {
            marker: Box::new(marker),
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Enqueues an offline outbox operation into `outbox_queue`.
    pub async fn enqueue_outbox(&self, item: NewOutboxItem) -> Result<i64, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::EnqueueOutbox {
            item: Box::new(item),
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Updates retry state/status of an outbox entry (e.g. `FAILED_PERMANENT` on HTTP `403`).
    pub async fn update_outbox_state(
        &self,
        client_msg_id: impl Into<String>,
        status: impl Into<String>,
        attempt_count: i64,
        next_retry_at_ms: i64,
        last_error_code: Option<String>,
    ) -> Result<bool, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::UpdateOutboxState {
            client_msg_id: client_msg_id.into(),
            status: status.into(),
            attempt_count,
            next_retry_at_ms,
            last_error_code,
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Deletes a completed outbox entry by `client_msg_id`.
    pub async fn delete_outbox_item(
        &self,
        client_msg_id: impl Into<String>,
    ) -> Result<bool, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::DeleteOutboxItem {
            client_msg_id: client_msg_id.into(),
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Upserts a local media cache metadata row into `media_cache`.
    pub async fn upsert_media_cache(&self, media: MediaCacheRow) -> Result<(), StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::UpsertMediaCache {
            media: Box::new(media),
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Marks evicted `media_cache` entries as `NOT_DOWNLOADED` and clears local/thumbnail paths
    /// while preserving all messages and conversation history (`US-031` AC#3).
    pub async fn evict_media_cache_entries(
        &self,
        media_ids: Vec<String>,
    ) -> Result<usize, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::EvictMediaCacheEntries { media_ids, reply })
            .await?;
        recv_reply(rx).await
    }

    /// Runs `PRAGMA wal_checkpoint(PASSIVE)` on the writer connection.
    pub async fn checkpoint_passive(&self) -> Result<WalCheckpointStats, StorageError> {
        self.call(|reply| WriteCommand::CheckpointPassive { reply })
            .await
    }

    /// Runs idle maintenance: `PRAGMA wal_checkpoint(TRUNCATE)` + `PRAGMA incremental_vacuum(N)`.
    pub async fn run_idle_maintenance(
        &self,
        vacuum_pages: u32,
    ) -> Result<MaintenanceStats, StorageError> {
        self.call(|reply| WriteCommand::RunIdleMaintenance {
            vacuum_pages,
            reply,
        })
        .await
    }

    /// Runs a single short `PRAGMA incremental_vacuum(pages)` step (with optional `TRUNCATE`
    /// checkpoint) so callers can yield between steps and abort on active calls (`MED-W51-04`).
    pub async fn run_incremental_vacuum_step(
        &self,
        pages: u32,
        run_checkpoint: bool,
    ) -> Result<IncrementalVacuumStepStats, StorageError> {
        self.call(|reply| WriteCommand::RunIncrementalVacuumStep {
            pages,
            run_checkpoint,
            reply,
        })
        .await
    }

    /// Runs the idempotent cold-start legacy preview self-heal once per database (`Sub-Wave 5.1A`).
    pub async fn heal_legacy_conversation_previews(
        &self,
        current_user_id: Option<String>,
    ) -> Result<usize, StorageError> {
        self.call(|reply| WriteCommand::HealLegacyConversationPreviews {
            current_user_id,
            reply,
        })
        .await
    }

    /// Recomputes `conversations.last_message_preview` from the latest stored message in `conversation_id`.
    pub async fn refresh_conversation_preview(
        &self,
        conversation_id: impl Into<String>,
        current_user_id: Option<String>,
    ) -> Result<Option<String>, StorageError> {
        let conversation_id = conversation_id.into();
        self.call(|reply| WriteCommand::RefreshConversationPreview {
            conversation_id,
            current_user_id,
            reply,
        })
        .await
    }

    /// Requests a graceful flush and clean termination of the Single-Writer OS thread.
    pub async fn shutdown(&self) -> Result<(), StorageError> {
        self.call(|reply| WriteCommand::Shutdown { reply }).await
    }

    async fn call<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<Result<T, StorageError>>) -> WriteCommand,
    ) -> Result<T, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(build(reply)).await?;
        recv_reply(rx).await
    }

    async fn send_cmd(&self, cmd: WriteCommand) -> Result<(), StorageError> {
        self.tx
            .send(cmd)
            .await
            .map_err(|_| StorageError::WriterClosed)
    }
}

async fn recv_reply<T>(rx: oneshot::Receiver<Result<T, StorageError>>) -> Result<T, StorageError> {
    rx.await.map_err(|_| StorageError::WriterClosed)?
}

#[cfg(test)]
mod tests;

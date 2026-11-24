//! Dedicated Single-Writer OS thread with bounded `mpsc` and batched `BEGIN IMMEDIATE`
//! transactions (`WP-04`, `ADR-002`, `database-design.md` §2.4).

mod commands;
mod conversations_sql;
mod messages_sql;
mod worker;

use std::fmt;
use std::thread;

use rusqlite::Connection;
use tokio::sync::{mpsc, oneshot};

use crate::storage::{
    ConversationMemberRow, ConversationRow, MaintenanceStats, MediaCacheRow, NewMessageRecord,
    NewOutboxItem, StorageError, SyncStateRow, UserCacheRecord, WalCheckpointStats,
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
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::SetLocalMeta {
            key: key.into(),
            value: value.into(),
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Deletes a key-value entry from `local_meta` (idempotent if key is absent).
    pub async fn delete_local_meta(&self, key: impl Into<String>) -> Result<(), StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::DeleteLocalMeta {
            key: key.into(),
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Upserts a user profile into `users_cache`.
    pub async fn upsert_user_cache(&self, user: UserCacheRecord) -> Result<(), StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::UpsertUserCache { user, reply })
            .await?;
        recv_reply(rx).await
    }

    /// Upserts a conversation summary row into `conversations`.
    pub async fn upsert_conversation(&self, conv: ConversationRow) -> Result<(), StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::UpsertConversation { conv, reply })
            .await?;
        recv_reply(rx).await
    }

    /// Deletes a conversation (cascading members, sync state, messages, outbox, media cache).
    pub async fn delete_conversation(
        &self,
        conversation_id: impl Into<String>,
    ) -> Result<(), StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::DeleteConversation {
            conversation_id: conversation_id.into(),
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Upserts a member into `conversation_members_cache`.
    pub async fn upsert_conversation_member(
        &self,
        member: ConversationMemberRow,
    ) -> Result<(), StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::UpsertConversationMember { member, reply })
            .await?;
        recv_reply(rx).await
    }

    /// Removes a member from `conversation_members_cache`.
    pub async fn remove_conversation_member(
        &self,
        conversation_id: impl Into<String>,
        user_id: impl Into<String>,
    ) -> Result<(), StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::RemoveConversationMember {
            conversation_id: conversation_id.into(),
            user_id: user_id.into(),
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Upserts per-conversation synchronization cursors into `sync_state`.
    pub async fn upsert_sync_state(&self, state: SyncStateRow) -> Result<(), StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::UpsertSyncState { state, reply })
            .await?;
        recv_reply(rx).await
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

    /// Updates a message body and `edited_at_ms`, triggering `trg_messages_au` to refresh `FTS5`.
    pub async fn edit_message(
        &self,
        conversation_id: impl Into<String>,
        server_msg_id: impl Into<String>,
        new_body_text: impl Into<String>,
        edited_at_ms: i64,
    ) -> Result<bool, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::EditMessage {
            conversation_id: conversation_id.into(),
            server_msg_id: server_msg_id.into(),
            new_body_text: new_body_text.into(),
            edited_at_ms,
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
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::CheckpointPassive { reply })
            .await?;
        recv_reply(rx).await
    }

    /// Runs idle maintenance: `PRAGMA wal_checkpoint(TRUNCATE)` + `PRAGMA incremental_vacuum(N)`.
    pub async fn run_idle_maintenance(
        &self,
        vacuum_pages: u32,
    ) -> Result<MaintenanceStats, StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::RunIdleMaintenance {
            vacuum_pages,
            reply,
        })
        .await?;
        recv_reply(rx).await
    }

    /// Requests a graceful flush and clean termination of the Single-Writer OS thread.
    pub async fn shutdown(&self) -> Result<(), StorageError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(WriteCommand::Shutdown { reply }).await?;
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

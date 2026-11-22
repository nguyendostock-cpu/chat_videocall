//! Dedicated Single-Writer OS thread with bounded `mpsc` and batched `BEGIN IMMEDIATE`
//! transactions (`WP-04`, `ADR-002`, `database-design.md` §2.4).

use std::fmt;
use std::thread;

use rusqlite::{Connection, TransactionBehavior, params};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, warn};

use crate::storage::{
    ConversationMemberRow, ConversationRow, MaintenanceStats, MediaCacheRow, NewMessageRecord,
    NewOutboxItem, StorageError, SyncStateRow, UserCacheRecord, WalCheckpointStats,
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

enum WriteCommand {
    SetLocalMeta {
        key: String,
        value: String,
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
        new_body_text: String,
        edited_at_ms: i64,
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
    UpsertMediaCache {
        media: Box<MediaCacheRow>,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    CheckpointPassive {
        reply: oneshot::Sender<Result<WalCheckpointStats, StorageError>>,
    },
    RunIdleMaintenance {
        vacuum_pages: u32,
        reply: oneshot::Sender<Result<MaintenanceStats, StorageError>>,
    },
    Shutdown {
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
}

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

fn writer_thread_loop(
    mut conn: Connection,
    mut rx: mpsc::Receiver<WriteCommand>,
    config: WriteBatchConfig,
) {
    let chunk_size = config.normalized_chunk_size();
    let auto_checkpoint_threshold = config.auto_checkpoint_writes.max(1);
    let mut writes_since_checkpoint: usize = 0;

    while let Some(cmd) = rx.blocking_recv() {
        let mut written_rows: usize = 0;
        let should_stop = handle_write_command(
            &mut conn,
            cmd,
            chunk_size,
            &mut written_rows,
            &mut writes_since_checkpoint,
        );

        if should_stop {
            break;
        }

        writes_since_checkpoint = writes_since_checkpoint.saturating_add(written_rows);
        if writes_since_checkpoint >= auto_checkpoint_threshold {
            match exec_wal_checkpoint(&conn, "PASSIVE") {
                Ok(stats) => {
                    debug!(
                        target: "core_sdk::storage::writer",
                        busy = stats.busy,
                        log_pages = stats.log_pages,
                        checkpointed_pages = stats.checkpointed_pages,
                        "auto wal_checkpoint(PASSIVE) completed"
                    );
                }
                Err(err) => {
                    warn!(
                        target: "core_sdk::storage::writer",
                        error = %err,
                        "auto wal_checkpoint(PASSIVE) failed"
                    );
                }
            }
            writes_since_checkpoint = 0;
        }
    }
}

#[allow(clippy::too_many_lines)]
fn handle_write_command(
    conn: &mut Connection,
    cmd: WriteCommand,
    chunk_size: usize,
    written_rows: &mut usize,
    writes_since_checkpoint: &mut usize,
) -> bool {
    match cmd {
        WriteCommand::SetLocalMeta { key, value, reply } => {
            let res = exec_immediate(conn, |tx| {
                tx.execute(
                    "INSERT INTO local_meta (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                )?;
                Ok(())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::UpsertUserCache { user, reply } => {
            let res = exec_immediate(conn, |tx| {
                tx.execute(
                    "INSERT INTO users_cache (id, username, display_name, avatar_media_id, is_blocked, updated_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(id) DO UPDATE SET
                         username = excluded.username,
                         display_name = excluded.display_name,
                         avatar_media_id = excluded.avatar_media_id,
                         is_blocked = excluded.is_blocked,
                         updated_at_ms = excluded.updated_at_ms",
                    params![
                        user.id,
                        user.username,
                        user.display_name,
                        user.avatar_media_id,
                        i64::from(user.is_blocked),
                        user.updated_at_ms
                    ],
                )?;
                Ok(())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::UpsertConversation { conv, reply } => {
            let res = exec_immediate(conn, |tx| {
                tx.execute(
                    "INSERT INTO conversations (
                         id, conv_type, title, avatar_media_id, my_role, current_epoch,
                         server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
                         last_message_preview, last_message_at_ms, updated_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                     ON CONFLICT(id) DO UPDATE SET
                         conv_type = excluded.conv_type,
                         title = excluded.title,
                         avatar_media_id = excluded.avatar_media_id,
                         my_role = excluded.my_role,
                         current_epoch = excluded.current_epoch,
                         server_head_seq = excluded.server_head_seq,
                         last_read_seq_id = excluded.last_read_seq_id,
                         unread_count = excluded.unread_count,
                         muted_until_ms = excluded.muted_until_ms,
                         last_message_preview = excluded.last_message_preview,
                         last_message_at_ms = excluded.last_message_at_ms,
                         updated_at_ms = excluded.updated_at_ms",
                    params![
                        conv.id,
                        conv.conv_type,
                        conv.title,
                        conv.avatar_media_id,
                        conv.my_role,
                        conv.current_epoch,
                        conv.server_head_seq,
                        conv.last_read_seq_id,
                        conv.unread_count,
                        conv.muted_until_ms,
                        conv.last_message_preview,
                        conv.last_message_at_ms,
                        conv.updated_at_ms
                    ],
                )?;
                Ok(())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::DeleteConversation {
            conversation_id,
            reply,
        } => {
            let res = exec_immediate(conn, |tx| {
                tx.execute(
                    "DELETE FROM conversations WHERE id = ?1",
                    params![conversation_id],
                )?;
                Ok(())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::UpsertConversationMember { member, reply } => {
            let res = exec_immediate(conn, |tx| {
                tx.execute(
                    "INSERT INTO conversation_members_cache (conversation_id, user_id, role, joined_at_ms)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(conversation_id, user_id) DO UPDATE SET
                         role = excluded.role,
                         joined_at_ms = excluded.joined_at_ms",
                    params![
                        member.conversation_id,
                        member.user_id,
                        member.role,
                        member.joined_at_ms
                    ],
                )?;
                Ok(())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::RemoveConversationMember {
            conversation_id,
            user_id,
            reply,
        } => {
            let res = exec_immediate(conn, |tx| {
                tx.execute(
                    "DELETE FROM conversation_members_cache
                     WHERE conversation_id = ?1 AND user_id = ?2",
                    params![conversation_id, user_id],
                )?;
                Ok(())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::UpsertSyncState { state, reply } => {
            let res = exec_immediate(conn, |tx| {
                tx.execute(
                    "INSERT INTO sync_state (
                         conversation_id, timeline_epoch, local_last_seq,
                         gap_fill_from_seq, gap_fill_to_seq, sync_status, last_synced_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(conversation_id) DO UPDATE SET
                         timeline_epoch = excluded.timeline_epoch,
                         local_last_seq = excluded.local_last_seq,
                         gap_fill_from_seq = excluded.gap_fill_from_seq,
                         gap_fill_to_seq = excluded.gap_fill_to_seq,
                         sync_status = excluded.sync_status,
                         last_synced_at_ms = excluded.last_synced_at_ms",
                    params![
                        state.conversation_id,
                        state.timeline_epoch,
                        state.local_last_seq,
                        state.gap_fill_from_seq,
                        state.gap_fill_to_seq,
                        state.sync_status,
                        state.last_synced_at_ms
                    ],
                )?;
                Ok(())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::InsertMessage { msg, reply } => {
            let res = exec_immediate(conn, |tx| {
                insert_message_sql(tx, &msg)?;
                Ok(tx.last_insert_rowid())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::UpsertMessagesBatch { messages, reply } => {
            let res = exec_messages_batch(conn, &messages, chunk_size);
            if let Ok(count) = res {
                *written_rows = count;
            }
            let _ = reply.send(res);
        }
        WriteCommand::AckOptimisticMessage {
            conversation_id,
            client_msg_id,
            server_msg_id,
            timeline_epoch,
            seq_id,
            reply,
        } => {
            let res = exec_immediate(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE messages
                     SET server_msg_id = ?1,
                         timeline_epoch = ?2,
                         seq_id = ?3,
                         send_status = 'SENT'
                     WHERE conversation_id = ?4 AND client_msg_id = ?5",
                    params![
                        server_msg_id,
                        timeline_epoch,
                        seq_id,
                        conversation_id,
                        client_msg_id
                    ],
                )?;
                Ok(changed > 0)
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::EditMessage {
            conversation_id,
            server_msg_id,
            new_body_text,
            edited_at_ms,
            reply,
        } => {
            let res = exec_immediate(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE messages
                     SET body_text = ?1, edited_at_ms = ?2
                     WHERE conversation_id = ?3 AND server_msg_id = ?4 AND revoked_at_ms IS NULL",
                    params![new_body_text, edited_at_ms, conversation_id, server_msg_id],
                )?;
                Ok(changed > 0)
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::RevokeMessage {
            conversation_id,
            server_msg_id,
            revoked_at_ms,
            reply,
        } => {
            let res = exec_immediate(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE messages
                     SET revoked_at_ms = ?1
                     WHERE conversation_id = ?2 AND server_msg_id = ?3",
                    params![revoked_at_ms, conversation_id, server_msg_id],
                )?;
                Ok(changed > 0)
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::InsertTimelineMarker { marker, reply } => {
            let res = exec_immediate(conn, |tx| {
                if marker.seq_sub_order != 1 {
                    return Err(StorageError::InvalidInput(
                        "timeline marker must have seq_sub_order = 1".to_owned(),
                    ));
                }
                if marker.seq_id.is_none() {
                    // Attempt direct INSERT so SQLite `chk_messages_marker_seq` enforces the DB rule.
                    insert_message_sql(tx, &marker)?;
                }
                let changed = tx.execute(
                    "INSERT OR IGNORE INTO messages (
                         server_msg_id, client_msg_id, conversation_id, timeline_epoch,
                         seq_id, seq_sub_order, sender_id, msg_type, body_text, media_id,
                         reply_to_msg_id, metadata_json, send_status, edited_at_ms,
                         revoked_at_ms, created_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                    params![
                        marker.server_msg_id,
                        marker.client_msg_id,
                        marker.conversation_id,
                        marker.timeline_epoch,
                        marker.seq_id,
                        marker.seq_sub_order,
                        marker.sender_id,
                        marker.msg_type,
                        marker.body_text,
                        marker.media_id,
                        marker.reply_to_msg_id,
                        marker.metadata_json,
                        marker.send_status,
                        marker.edited_at_ms,
                        marker.revoked_at_ms,
                        marker.created_at_ms
                    ],
                )?;
                Ok(changed > 0)
            });
            if matches!(res, Ok(true)) {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::EnqueueOutbox { item, reply } => {
            let res = exec_immediate(conn, |tx| {
                tx.execute(
                    "INSERT INTO outbox_queue (
                         client_msg_id, conversation_id, payload_type, payload_blob,
                         local_file_path, status, attempt_count, next_retry_at_ms, created_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, 'PENDING', 0, ?6, ?7)",
                    params![
                        item.client_msg_id,
                        item.conversation_id,
                        item.payload_type,
                        item.payload_blob,
                        item.local_file_path,
                        item.next_retry_at_ms,
                        item.created_at_ms
                    ],
                )?;
                Ok(tx.last_insert_rowid())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::UpdateOutboxState {
            client_msg_id,
            status,
            attempt_count,
            next_retry_at_ms,
            last_error_code,
            reply,
        } => {
            let res = exec_immediate(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE outbox_queue
                     SET status = ?1,
                         attempt_count = ?2,
                         next_retry_at_ms = ?3,
                         last_error_code = ?4
                     WHERE client_msg_id = ?5",
                    params![
                        status,
                        attempt_count,
                        next_retry_at_ms,
                        last_error_code,
                        client_msg_id
                    ],
                )?;
                Ok(changed > 0)
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::DeleteOutboxItem {
            client_msg_id,
            reply,
        } => {
            let res = exec_immediate(conn, |tx| {
                let changed = tx.execute(
                    "DELETE FROM outbox_queue WHERE client_msg_id = ?1",
                    params![client_msg_id],
                )?;
                Ok(changed > 0)
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::UpsertMediaCache { media, reply } => {
            let res = exec_immediate(conn, |tx| {
                tx.execute(
                    "INSERT INTO media_cache (
                         media_id, conversation_id, file_name, mime_type, size_bytes,
                         width, height, local_path, thumbnail_path, download_status,
                         last_accessed_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                     ON CONFLICT(media_id) DO UPDATE SET
                         file_name = excluded.file_name,
                         mime_type = excluded.mime_type,
                         size_bytes = excluded.size_bytes,
                         width = excluded.width,
                         height = excluded.height,
                         local_path = excluded.local_path,
                         thumbnail_path = excluded.thumbnail_path,
                         download_status = excluded.download_status,
                         last_accessed_at_ms = excluded.last_accessed_at_ms",
                    params![
                        media.media_id,
                        media.conversation_id,
                        media.file_name,
                        media.mime_type,
                        media.size_bytes,
                        media.width,
                        media.height,
                        media.local_path,
                        media.thumbnail_path,
                        media.download_status,
                        media.last_accessed_at_ms
                    ],
                )?;
                Ok(())
            });
            if res.is_ok() {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::CheckpointPassive { reply } => {
            let res = exec_wal_checkpoint(conn, "PASSIVE");
            if res.is_ok() {
                *writes_since_checkpoint = 0;
            }
            let _ = reply.send(res);
        }
        WriteCommand::RunIdleMaintenance {
            vacuum_pages,
            reply,
        } => {
            let res = exec_idle_maintenance(conn, vacuum_pages);
            if res.is_ok() {
                *writes_since_checkpoint = 0;
            }
            let _ = reply.send(res);
        }
        WriteCommand::Shutdown { reply } => {
            let res = exec_wal_checkpoint(conn, "PASSIVE").map(|_| ());
            let _ = reply.send(res);
            return true;
        }
    }

    false
}

fn exec_immediate<T, F>(conn: &mut Connection, op: F) -> Result<T, StorageError>
where
    F: FnOnce(&rusqlite::Transaction<'_>) -> Result<T, StorageError>,
{
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = op(&tx)?;
    tx.commit()?;
    Ok(result)
}

fn insert_message_sql(
    tx: &rusqlite::Transaction<'_>,
    msg: &NewMessageRecord,
) -> Result<(), StorageError> {
    tx.execute(
        "INSERT INTO messages (
             server_msg_id, client_msg_id, conversation_id, timeline_epoch,
             seq_id, seq_sub_order, sender_id, msg_type, body_text, media_id,
             reply_to_msg_id, metadata_json, send_status, edited_at_ms,
             revoked_at_ms, created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            msg.server_msg_id,
            msg.client_msg_id,
            msg.conversation_id,
            msg.timeline_epoch,
            msg.seq_id,
            msg.seq_sub_order,
            msg.sender_id,
            msg.msg_type,
            msg.body_text,
            msg.media_id,
            msg.reply_to_msg_id,
            msg.metadata_json,
            msg.send_status,
            msg.edited_at_ms,
            msg.revoked_at_ms,
            msg.created_at_ms
        ],
    )?;
    Ok(())
}

fn exec_messages_batch(
    conn: &mut Connection,
    messages: &[NewMessageRecord],
    chunk_size: usize,
) -> Result<usize, StorageError> {
    let mut processed = 0_usize;

    for chunk in messages.chunks(chunk_size) {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO messages (
                     server_msg_id, client_msg_id, conversation_id, timeline_epoch,
                     seq_id, seq_sub_order, sender_id, msg_type, body_text, media_id,
                     reply_to_msg_id, metadata_json, send_status, edited_at_ms,
                     revoked_at_ms, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                 ON CONFLICT(conversation_id, client_msg_id) DO UPDATE SET
                     server_msg_id = COALESCE(excluded.server_msg_id, messages.server_msg_id),
                     timeline_epoch = excluded.timeline_epoch,
                     seq_id = COALESCE(excluded.seq_id, messages.seq_id),
                     body_text = excluded.body_text,
                     send_status = excluded.send_status,
                     edited_at_ms = excluded.edited_at_ms,
                     revoked_at_ms = excluded.revoked_at_ms",
            )?;

            for msg in chunk {
                stmt.execute(params![
                    msg.server_msg_id,
                    msg.client_msg_id,
                    msg.conversation_id,
                    msg.timeline_epoch,
                    msg.seq_id,
                    msg.seq_sub_order,
                    msg.sender_id,
                    msg.msg_type,
                    msg.body_text,
                    msg.media_id,
                    msg.reply_to_msg_id,
                    msg.metadata_json,
                    msg.send_status,
                    msg.edited_at_ms,
                    msg.revoked_at_ms,
                    msg.created_at_ms
                ])?;
                processed = processed.saturating_add(1);
            }
        }
        tx.commit()?;
    }

    Ok(processed)
}

fn exec_wal_checkpoint(conn: &Connection, mode: &str) -> Result<WalCheckpointStats, StorageError> {
    let sql = match mode {
        "PASSIVE" => "PRAGMA wal_checkpoint(PASSIVE);",
        "TRUNCATE" => "PRAGMA wal_checkpoint(TRUNCATE);",
        other => {
            return Err(StorageError::InvalidInput(format!(
                "unsupported wal_checkpoint mode: {other}"
            )));
        }
    };

    let stats = conn.query_row(sql, [], |row| {
        Ok(WalCheckpointStats {
            busy: row.get(0)?,
            log_pages: row.get(1)?,
            checkpointed_pages: row.get(2)?,
        })
    })?;
    Ok(stats)
}

fn exec_idle_maintenance(
    conn: &Connection,
    vacuum_pages: u32,
) -> Result<MaintenanceStats, StorageError> {
    let pages = if vacuum_pages == 0 {
        DEFAULT_INCREMENTAL_VACUUM_PAGES
    } else {
        vacuum_pages
    };
    let checkpoint = exec_wal_checkpoint(conn, "TRUNCATE")?;
    conn.execute_batch(&format!("PRAGMA incremental_vacuum({pages});"))?;
    Ok(MaintenanceStats {
        checkpoint,
        vacuum_pages_requested: pages,
    })
}

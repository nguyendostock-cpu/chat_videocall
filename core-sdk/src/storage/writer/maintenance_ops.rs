//! WAL checkpoint, idle maintenance, media cache & conversation preview backfill/refresh helpers
//! plus corresponding [`SqliteWriterHandle`] methods (`BLK-W51-03`, Wave 5.2 `M2`).

use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::Duration;

use rusqlite::Connection;
use tokio::sync::mpsc;

use crate::storage::preview_backfill::{
    heal_legacy_previews_if_needed, recompute_conversation_preview_in_tx,
};
use crate::storage::{
    IncrementalVacuumStepStats, MaintenanceStats, MediaCacheRow, StorageError, WalCheckpointStats,
};

use super::SqliteWriterHandle;
use super::commands::{CancelledOutboxItem, DEFAULT_INCREMENTAL_VACUUM_PAGES, WriteCommand};
use super::conversations_sql::exec_immediate;

const SYNC_CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

impl SqliteWriterHandle {
    /// Synchronous counterpart of [`Self::cancel_pending_outbox_message`] for sync FFI boundaries.
    pub fn cancel_pending_outbox_message_sync(
        &self,
        client_msg_id: impl Into<String>,
        current_user_id: Option<String>,
        payload_type_filter: Option<String>,
    ) -> Result<Option<CancelledOutboxItem>, StorageError> {
        let (reply, rx) = std_mpsc::sync_channel(1);
        let cmd = WriteCommand::CancelPendingOutboxMessageSync {
            client_msg_id: client_msg_id.into(),
            current_user_id,
            payload_type_filter,
            reply,
        };
        match self.tx.try_send(cmd) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(cmd)) => {
                let tx = self.tx.clone();
                let _ = thread::Builder::new()
                    .name("core-sdk-cancel-relay".to_owned())
                    .spawn(move || {
                        let _ = tx.blocking_send(cmd);
                    });
            }
            Err(mpsc::error::TrySendError::Closed(_)) => return Err(StorageError::WriterClosed),
        }
        rx.recv_timeout(SYNC_CANCEL_TIMEOUT)
            .map_err(|_| StorageError::WriterClosed)?
    }

    /// Upserts a local media cache metadata row into `media_cache`.
    pub async fn upsert_media_cache(&self, media: MediaCacheRow) -> Result<(), StorageError> {
        self.call(|reply| WriteCommand::UpsertMediaCache {
            media: Box::new(media),
            reply,
        })
        .await
    }

    /// Marks evicted `media_cache` entries as `NOT_DOWNLOADED` while preserving messages.
    pub async fn evict_media_cache_entries(
        &self,
        media_ids: Vec<String>,
    ) -> Result<usize, StorageError> {
        self.call(|reply| WriteCommand::EvictMediaCacheEntries { media_ids, reply })
            .await
    }

    /// Deletes a single `media_cache` row by `media_id` (e.g. failed staging or cancelled upload).
    pub async fn delete_media_cache_entry(
        &self,
        media_id: impl Into<String>,
    ) -> Result<bool, StorageError> {
        let media_id = media_id.into();
        self.call(|reply| WriteCommand::DeleteMediaCacheEntry { media_id, reply })
            .await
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
}

pub(super) fn exec_wal_checkpoint(
    conn: &Connection,
    mode: &str,
) -> Result<WalCheckpointStats, StorageError> {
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

pub(super) fn exec_idle_maintenance(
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

pub(super) fn exec_incremental_vacuum_step(
    conn: &Connection,
    vacuum_pages: u32,
    run_checkpoint: bool,
) -> Result<IncrementalVacuumStepStats, StorageError> {
    let pages = if vacuum_pages == 0 {
        DEFAULT_INCREMENTAL_VACUUM_PAGES
    } else {
        vacuum_pages
    };
    let freelist_before = read_freelist_count(conn)?;
    let checkpoint = if run_checkpoint {
        exec_wal_checkpoint(conn, "TRUNCATE")?
    } else {
        WalCheckpointStats {
            busy: 0,
            log_pages: 0,
            checkpointed_pages: 0,
        }
    };
    if freelist_before > 0 {
        conn.execute_batch(&format!("PRAGMA incremental_vacuum({pages});"))?;
    }
    let freelist_after = read_freelist_count(conn)?;
    Ok(IncrementalVacuumStepStats {
        checkpoint,
        freelist_count_before: freelist_before,
        freelist_count_after: freelist_after,
        pages_requested: pages,
    })
}

fn read_freelist_count(conn: &Connection) -> Result<u64, StorageError> {
    let count: i64 = conn.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
    Ok(u64::try_from(count.max(0)).unwrap_or(0))
}

pub(super) fn exec_heal_legacy_previews(
    conn: &mut Connection,
    current_user_id: Option<&str>,
) -> Result<usize, StorageError> {
    heal_legacy_previews_if_needed(conn, current_user_id)
}

pub(super) fn exec_refresh_conversation_preview(
    conn: &mut Connection,
    conversation_id: &str,
    current_user_id: Option<&str>,
) -> Result<Option<String>, StorageError> {
    exec_immediate(conn, |tx| {
        recompute_conversation_preview_in_tx(tx, conversation_id, current_user_id)
    })
}

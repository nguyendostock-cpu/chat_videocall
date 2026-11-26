//! WAL checkpoint, idle maintenance, and conversation preview backfill/refresh helpers
//! executed on the dedicated Single-Writer `SQLite` OS thread (`BLK-W51-03`).

use rusqlite::Connection;

use crate::storage::preview_backfill::{
    heal_legacy_previews_if_needed, recompute_conversation_preview_in_tx,
};
use crate::storage::{
    IncrementalVacuumStepStats, MaintenanceStats, StorageError, WalCheckpointStats,
};

use super::commands::DEFAULT_INCREMENTAL_VACUUM_PAGES;
use super::conversations_sql::exec_immediate;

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

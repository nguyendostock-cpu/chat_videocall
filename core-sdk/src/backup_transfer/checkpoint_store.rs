//! `SQLite` `v2` `backup_transfer_state` checkpoint persistence and clean rollback support
//! for resumable LAN QR history transfers (`US-032` AC#3, `database-design.md` §2.5).

use std::fs;
use std::path::{Component, Path};

use rusqlite::{Connection, OptionalExtension, params};

use super::BackupTransferError;
use super::lan_crypto::validate_lan_session_id;

const SQL_UPSERT_CHECKPOINT: &str = r"
INSERT INTO backup_transfer_state (
    session_id, direction, peer_sas_code, chunk_size_bytes, total_chunks,
    completed_chunks, last_acked_chunk_idx, total_bytes, transferred_bytes,
    archive_sha256_hex, temp_file_path, status, started_at_ms, updated_at_ms
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
ON CONFLICT(session_id) DO UPDATE SET
    peer_sas_code = excluded.peer_sas_code,
    completed_chunks = excluded.completed_chunks,
    last_acked_chunk_idx = excluded.last_acked_chunk_idx,
    transferred_bytes = excluded.transferred_bytes,
    archive_sha256_hex = excluded.archive_sha256_hex,
    temp_file_path = excluded.temp_file_path,
    status = excluded.status,
    updated_at_ms = excluded.updated_at_ms
";

const SQL_LOAD_CHECKPOINT: &str = r"
SELECT session_id, direction, peer_sas_code, chunk_size_bytes, total_chunks,
       completed_chunks, last_acked_chunk_idx, total_bytes, transferred_bytes,
       archive_sha256_hex, temp_file_path, status, started_at_ms, updated_at_ms
FROM backup_transfer_state
WHERE session_id = ?1
";

const SQL_UPDATE_STATUS: &str = r"
UPDATE backup_transfer_state
SET status = ?1, updated_at_ms = ?2
WHERE session_id = ?3
";

/// Persisted checkpoint row in `backup_transfer_state` (`SQLite` `v2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferCheckpoint {
    pub session_id: String,
    pub direction: String,
    pub peer_sas_code: Option<String>,
    pub chunk_size_bytes: i64,
    pub total_chunks: i64,
    pub completed_chunks: i64,
    pub last_acked_chunk_idx: i64,
    pub total_bytes: i64,
    pub transferred_bytes: i64,
    pub archive_sha256_hex: Option<String>,
    pub temp_file_path: Option<String>,
    pub status: String,
    pub started_at_ms: i64,
    pub updated_at_ms: i64,
}

impl TransferCheckpoint {
    /// Returns the next chunk index to request on reconnect (`last_acked_chunk_idx + 1`).
    #[must_use]
    pub fn next_resume_chunk(&self) -> u32 {
        let next = self.last_acked_chunk_idx.saturating_add(1).max(0);
        u32::try_from(next).unwrap_or(0)
    }
}

/// Inserts or updates a `backup_transfer_state` checkpoint row.
pub fn upsert_checkpoint(
    conn: &Connection,
    cp: &TransferCheckpoint,
) -> Result<(), BackupTransferError> {
    conn.execute(
        SQL_UPSERT_CHECKPOINT,
        params![
            cp.session_id,
            cp.direction,
            cp.peer_sas_code,
            cp.chunk_size_bytes,
            cp.total_chunks,
            cp.completed_chunks,
            cp.last_acked_chunk_idx,
            cp.total_bytes,
            cp.transferred_bytes,
            cp.archive_sha256_hex,
            cp.temp_file_path,
            cp.status,
            cp.started_at_ms,
            cp.updated_at_ms
        ],
    )?;
    Ok(())
}

/// Loads a persisted `backup_transfer_state` checkpoint by `session_id`.
pub fn load_checkpoint(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<TransferCheckpoint>, BackupTransferError> {
    let row = conn
        .query_row(SQL_LOAD_CHECKPOINT, params![session_id], |r| {
            Ok(TransferCheckpoint {
                session_id: r.get(0)?,
                direction: r.get(1)?,
                peer_sas_code: r.get(2)?,
                chunk_size_bytes: r.get(3)?,
                total_chunks: r.get(4)?,
                completed_chunks: r.get(5)?,
                last_acked_chunk_idx: r.get(6)?,
                total_bytes: r.get(7)?,
                transferred_bytes: r.get(8)?,
                archive_sha256_hex: r.get(9)?,
                temp_file_path: r.get(10)?,
                status: r.get(11)?,
                started_at_ms: r.get(12)?,
                updated_at_ms: r.get(13)?,
            })
        })
        .optional()?;
    Ok(row)
}

/// Updates only `status` and `updated_at_ms` of an existing checkpoint.
pub fn mark_checkpoint_status(
    conn: &Connection,
    session_id: &str,
    status: &str,
    updated_at_ms: i64,
) -> Result<(), BackupTransferError> {
    conn.execute(
        SQL_UPDATE_STATUS,
        params![status, updated_at_ms, session_id],
    )?;
    Ok(())
}

/// Cleans up any staged `.lan.part` file and marks the session `CANCELED` or `FAILED`
/// without altering any conversation or message rows on the destination database.
pub fn rollback_transfer(
    conn: &Connection,
    session_id: &str,
    final_status: &str,
    updated_at_ms: i64,
) -> Result<(), BackupTransferError> {
    validate_lan_session_id(session_id)?;
    let expected_name = format!("{session_id}.lan.part");
    if let Some(cp) = load_checkpoint(conn, session_id)?
        && let Some(ref tmp_path) = cp.temp_file_path
    {
        let p = Path::new(tmp_path);
        let has_parent_dir = p.components().any(|c| matches!(c, Component::ParentDir));
        let matches_name = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == expected_name);
        if has_parent_dir || !matches_name {
            return Err(BackupTransferError::InvalidInput(
                "refusing to delete unexpected staging path during rollback".to_owned(),
            ));
        }
        if p.exists() {
            fs::remove_file(p)?;
        }
    }
    mark_checkpoint_status(conn, session_id, final_status, updated_at_ms)?;
    Ok(())
}

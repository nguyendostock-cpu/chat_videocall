//! Pre-flight disk headroom guard for heavy storage operations (`BLK-W51-02`, `HRK-W51-06`,
//! `STO-06`, ADR-S4).
//!
//! Preserves the 17 canonical `CoreErrorCode` variants by returning
//! `CoreErrorCode::QuotaExceeded` with `user_hint_key = "error.storage.insufficient_headroom"`.

use std::fs;
use std::path::{Path, PathBuf};

use super::error::{CoreError, CoreErrorCode};
use super::phase4_disk_probe::probe_disk_space_readonly;
use super::runtime::CoreRuntime;

/// Mandatory safety headroom margin (`16 MiB`) added on top of `2 * operation_bytes`.
pub(super) const HEADROOM_SAFETY_MARGIN_BYTES: u64 = 16 * 1024 * 1024;
/// Canonical localization hint key for insufficient free storage headroom.
pub(super) const HINT_INSUFFICIENT_HEADROOM: &str = "error.storage.insufficient_headroom";

/// Pure calculation: `required = 2 * base_bytes + 16 MiB`.
#[must_use]
pub(super) const fn required_headroom_bytes(base_bytes: u64) -> u64 {
    base_bytes
        .saturating_mul(2)
        .saturating_add(HEADROOM_SAFETY_MARGIN_BYTES)
}

/// Checks `available_bytes >= required_headroom_bytes(base_bytes)`, returning
/// `CoreErrorCode::QuotaExceeded` (`error.storage.insufficient_headroom`) on failure.
pub(super) fn check_headroom_bytes(available_bytes: u64, base_bytes: u64) -> Result<(), CoreError> {
    if available_bytes < required_headroom_bytes(base_bytes) {
        return Err(insufficient_headroom_error());
    }
    Ok(())
}

/// Ensures free space covers `2 * (db_bytes + wal_bytes) + 16 MiB` before `enable_encrypted_db`
/// or `export_encrypted_backup`.
pub(super) async fn ensure_db_operation_headroom(rt: &CoreRuntime) -> Result<(), CoreError> {
    let db_path = PathBuf::from(&rt.config().db_dir_path).join("chat_core.db");
    let db_and_wal = measure_db_and_wal_bytes(&db_path);
    let (available_bytes, _) = probe_disk_space_readonly(rt).await;
    check_headroom_bytes(available_bytes, db_and_wal)
}

/// Ensures free space covers `2 * file_bytes + 16 MiB` before `import_encrypted_backup`.
pub(super) async fn ensure_backup_file_headroom(
    rt: &CoreRuntime,
    src_path: &Path,
) -> Result<(), CoreError> {
    let file_bytes = fs::metadata(src_path).map_or(0, |meta| meta.len());
    let (available_bytes, _) = probe_disk_space_readonly(rt).await;
    check_headroom_bytes(available_bytes, file_bytes)
}

/// Ensures free space covers `2 * total_bytes + 16 MiB` before `lan_transfer_start_receiver`.
pub(super) async fn ensure_payload_headroom(
    rt: &CoreRuntime,
    total_bytes: u64,
) -> Result<(), CoreError> {
    let (available_bytes, _) = probe_disk_space_readonly(rt).await;
    check_headroom_bytes(available_bytes, total_bytes)
}

/// Measures on-disk size of `db_path` + `db_path-wal` (returns `0` for absent files).
#[must_use]
pub(super) fn measure_db_and_wal_bytes(db_path: &Path) -> u64 {
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal_path = PathBuf::from(wal_os);
    let db_len = fs::metadata(db_path).map_or(0, |m| m.len());
    let wal_len = fs::metadata(&wal_path).map_or(0, |m| m.len());
    db_len.saturating_add(wal_len)
}

#[must_use]
fn insufficient_headroom_error() -> CoreError {
    CoreError {
        code: CoreErrorCode::QuotaExceeded,
        is_retryable: false,
        retry_after_ms: None,
        user_hint_key: HINT_INSUFFICIENT_HEADROOM.to_owned(),
    }
}

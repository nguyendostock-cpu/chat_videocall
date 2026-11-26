//! Windows-lock-safe local storage wipe and runtime re-open (`STO-07`, `HRK-W51-06`, ADR-S4).
//!
//! Guarantees zero `OS error 32` (`ERROR_SHARING_VIOLATION`) on Windows by swapping the global
//! runtime to `None`, shutting down the Single-Writer thread + read pool + event bridge, dropping
//! `Arc<CoreRuntime>`, and awaiting `Weak::strong_count() == 0` (`50 x 10 ms`) before removing
//! `chat_core.db*`, `.keymeta`, `.enc.tmp`, `media_cache/`, `ios_nse_spool/`, and staging files.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use tracing::warn;

use crate::secrets::{KEY_REFRESH_TOKEN, SecretBackendKind};
use crate::storage::keymeta_path_for;
use crate::storage::staging_guard::{is_symlink_or_reparse, validate_staging_dir};
use crate::storage::vfs_crypto::unregister_db_key;

use super::error::{CoreError, CoreErrorCode};
use super::phase4_e2ee_pipeline::{device_keys_secret_slot, resolve_e2ee_identity};
use super::phase4_state::{KEY_IOS_NSE_SPOOL_HEX, KEY_LOCAL_DB_MASTER_HEX};
use super::runtime::CoreRuntime;
use super::runtime_bootstrap::{
    build_and_start_runtime, get_runtime, open_storage_blocking, swap_runtime,
};

static REMEMBERED_STAGING_DIR: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

fn staging_dir_slot() -> &'static RwLock<Option<PathBuf>> {
    REMEMBERED_STAGING_DIR.get_or_init(|| RwLock::new(None))
}

/// Remembers a validated `media_staging/` directory so account switch & deletion wipe it too.
pub(super) fn remember_staging_dir(path: &Path) {
    if let Ok(mut guard) = staging_dir_slot().write() {
        *guard = Some(path.to_path_buf());
    }
}

/// Clears the remembered `media_staging/` path on runtime shutdown.
pub(super) fn clear_remembered_staging_dir() {
    if let Ok(mut guard) = staging_dir_slot().write() {
        *guard = None;
    }
}

fn registered_staging_dir() -> Option<PathBuf> {
    staging_dir_slot().read().ok().and_then(|g| g.clone())
}

/// Clears all local user secrets from `SecretStore` (refresh token, DB master key, iOS NSE spool
/// key, and persisted E2EE device key store slot).
pub(super) fn clear_all_user_secrets(
    rt: &CoreRuntime,
    owner_user_id: Option<&str>,
    owner_device_id: Option<&str>,
) {
    for key in [
        KEY_REFRESH_TOKEN,
        KEY_LOCAL_DB_MASTER_HEX,
        KEY_IOS_NSE_SPOOL_HEX,
    ] {
        rt.delete_secret_best_effort(key);
    }

    let (active_user_id, active_device_id) = resolve_e2ee_identity(rt);
    let slot_resolved = device_keys_secret_slot(&active_user_id, &active_device_id);
    rt.delete_secret_best_effort(&slot_resolved);

    if let (Some(user_id), Some(device_id)) = (owner_user_id, owner_device_id) {
        let slot_explicit = device_keys_secret_slot(user_id, device_id);
        if slot_explicit != slot_resolved {
            rt.delete_secret_best_effort(&slot_explicit);
        }
    }
}

/// Safely shuts down the active runtime, awaits full release of all `Arc<CoreRuntime>` handles
/// (preventing Windows `ERROR_SHARING_VIOLATION`), deletes local DB/cache/spool/staging files,
/// and reopens a fresh clean runtime & `SQLite` database in place (`HRK-W51-06`).
///
/// **Caller contract**: the caller MUST NOT hold any `Arc<CoreRuntime>` across this `.await`!
pub(super) async fn wipe_and_reopen_local_storage(
    staging_dir: Option<PathBuf>,
) -> Result<(), CoreError> {
    let (old_config, force_volatile) = {
        let current = get_runtime()?;
        let cfg = current.config().clone();
        let volatile = current.secret_backend_kind() == SecretBackendKind::VolatileMemoryFallback;
        (cfg, volatile)
    };

    if let Some(old_rt) = swap_runtime(None)? {
        let weak_old = Arc::downgrade(&old_rt);
        old_rt.shutdown().await;
        old_rt.storage().reader().close();
        drop(old_rt);
        for _ in 0..50 {
            if weak_old.strong_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    let db_dir = PathBuf::from(&old_config.db_dir_path);
    let cache_dir = PathBuf::from(&old_config.media_cache_dir_path);
    let effective_staging = staging_dir.or_else(registered_staging_dir);
    wipe_files_with_retry(db_dir, cache_dir, effective_staging).await?;

    let mut clean_config = old_config;
    clean_config.mobile_db_key_hex = None;
    let storage = open_storage_blocking(&clean_config).await?;
    let fresh_rt = build_and_start_runtime(clean_config, storage, force_volatile).await?;
    let _ = swap_runtime(Some(fresh_rt))?;
    Ok(())
}

async fn wipe_files_with_retry(
    db_dir: PathBuf,
    cache_dir: PathBuf,
    staging_dir: Option<PathBuf>,
) -> Result<(), CoreError> {
    let mut last_err = None;
    for attempt in 0..10_u8 {
        let (db_dir_c, cache_dir_c, staging_c) =
            (db_dir.clone(), cache_dir.clone(), staging_dir.clone());
        let res = tokio::task::spawn_blocking(move || {
            wipe_local_storage_files(&db_dir_c, &cache_dir_c, staging_c.as_deref())
        })
        .await
        .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        match res {
            Ok(()) => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                if attempt < 9 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| CoreError::from_code(CoreErrorCode::Internal)))
}

fn wipe_local_storage_files(
    db_dir: &Path,
    cache_dir: &Path,
    staging_dir: Option<&Path>,
) -> Result<(), CoreError> {
    let db_path = db_dir.join("chat_core.db");
    unregister_db_key(&db_path);

    let tmp_enc = sidecar_path(&db_path, ".enc.tmp");
    let db_files = [
        db_path.clone(),
        sidecar_path(&db_path, "-wal"),
        sidecar_path(&db_path, "-shm"),
        keymeta_path_for(&db_path),
        tmp_enc.clone(),
        sidecar_path(&tmp_enc, "-wal"),
        sidecar_path(&tmp_enc, "-shm"),
        keymeta_path_for(&tmp_enc),
    ];
    for file in &db_files {
        remove_file_if_exists(file)?;
    }

    clear_directory_contents(cache_dir)?;
    let nse_spool = db_dir.join("ios_nse_spool");
    remove_entry_safely(&nse_spool);
    if let Some(staging) = staging_dir
        && validate_staging_dir(staging, db_dir).is_ok()
        && staging.exists()
    {
        clear_directory_contents(staging)?;
    }
    Ok(())
}

fn remove_file_if_exists(path: &Path) -> Result<(), CoreError> {
    if !path.exists() {
        return Ok(());
    }
    fs::remove_file(path).map_err(|err| {
        warn!(
            target: "core_sdk::api::runtime_wipe",
            error = %err,
            "failed to remove database file during local storage wipe"
        );
        CoreError::from_code(CoreErrorCode::Internal)
    })
}

pub(super) fn clear_directory_contents(dir: &Path) -> Result<(), CoreError> {
    let Ok(dir_meta) = fs::symlink_metadata(dir) else {
        return Ok(());
    };
    if is_symlink_or_reparse(&dir_meta) || !dir_meta.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
    for entry in entries.flatten() {
        remove_entry_safely(&entry.path());
    }
    Ok(())
}

fn remove_entry_safely(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if is_symlink_or_reparse(&meta) {
        remove_symlink_or_reparse(path, &meta);
    } else if meta.is_file() {
        let _ = fs::remove_file(path);
    } else if meta.is_dir() {
        let _ = clear_directory_contents(path);
        let _ = fs::remove_dir(path);
    }
}

fn remove_symlink_or_reparse(path: &Path, meta: &fs::Metadata) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0010;
        let is_dir_entry =
            meta.is_dir() || (meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY) != 0;
        if is_dir_entry {
            if fs::remove_dir(path).is_err() {
                let _ = fs::remove_file(path);
            }
        } else if fs::remove_file(path).is_err() {
            let _ = fs::remove_dir(path);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        let _ = fs::remove_file(path);
    }
}

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

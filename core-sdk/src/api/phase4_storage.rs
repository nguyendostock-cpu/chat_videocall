//! Phase 4 Encrypted `SQLite` VFS (`ChaCha20` + `HKDF` + `.keymeta`), Encrypt-in-Place migration,
//! recovery unlock, and Low-Storage `< 50 MiB` LRU media eviction FRB v2 APIs (`US-031`, `US-032`).
// FRB v2 requires owned parameters at the FFI boundary.
#![allow(clippy::needless_pass_by_value)]

use std::path::PathBuf;
use std::time::Instant;

use argon2::{Algorithm, Argon2, Params, Version};
use zeroize::Zeroize as _;

use crate::secrets::SecretString;
use crate::storage::{
    CURRENT_SCHEMA_VERSION, DbConnectionFactory, KEYMETA_SALT_LEN, LOW_DISK_THRESHOLD_BYTES,
    LowDiskPolicy, MasterDbKey, evict_lru_media_if_low_disk, keymeta_path_for, read_keymeta_salt,
};

use super::dto_phase4::{
    DbEncryptionMigrationReportDto, DbEncryptionStatusDto, StoragePressureReportDto,
};
use super::error::{CoreError, CoreErrorCode};
use super::phase4_disk_probe::{
    probe_and_evict_if_low_disk, record_low_storage_eviction_telemetry,
};
use super::phase4_state::KEY_LOCAL_DB_MASTER_HEX;
use super::phase4_transport_bridge::record_sqlite_health_telemetry;
use super::runtime::{CoreRuntime, get_runtime};
use super::runtime_bootstrap::reopen_runtime_with_encryption_key;

const VFS_SCHEME_PLAINTEXT: &str = "PLAINTEXT";
const VFS_SCHEME_CHACHA20: &str = "CHACHA20_HKDF_VFS_V1";
const DB_RECOVERY_ARGON2_M_COST_KIB: u32 = 32_768;
const DB_RECOVERY_ARGON2_T_COST: u32 = 2;
const DB_RECOVERY_ARGON2_P_COST: u32 = 1;

/// Returns the current Pure-Rust Encrypting `SQLite` VFS encryption status (`US-032`).
pub async fn get_local_db_encryption_status() -> Result<DbEncryptionStatusDto, CoreError> {
    let rt = get_runtime()?;
    let db_path = PathBuf::from(&rt.config().db_dir_path).join("chat_core.db");
    let keymeta_exists = keymeta_path_for(&db_path).exists();
    let is_plaintext = DbConnectionFactory::is_plaintext_sqlite_header(&db_path).unwrap_or(true);
    let is_encrypted = keymeta_exists && !is_plaintext;
    let has_key = rt.phase4().has_db_key();
    let message_count = count_local_messages(&rt).await.unwrap_or(0);

    Ok(DbEncryptionStatusDto {
        is_encrypted,
        vfs_scheme: if is_encrypted {
            VFS_SCHEME_CHACHA20.to_owned()
        } else {
            VFS_SCHEME_PLAINTEXT.to_owned()
        },
        schema_version: CURRENT_SCHEMA_VERSION,
        keymeta_verified: is_encrypted && has_key,
        is_locked: is_encrypted && !has_key,
        message_count,
    })
}

/// Performs atomic Encrypt-in-Place migration from plaintext `SQLite` to `chat_chacha20_vfs` (`US-032`).
pub async fn enable_encrypted_db(
    key_hex: Option<String>,
) -> Result<DbEncryptionMigrationReportDto, CoreError> {
    let started = Instant::now();
    let resolved_key = {
        let rt = get_runtime()?;
        resolve_or_generate_db_key(&rt, key_hex)?
    };
    let migrated_from_plaintext = reopen_runtime_with_encryption_key(resolved_key).await?;

    let updated_rt = get_runtime()?;
    let (total_pages, integrity_ok) = inspect_db_pages_and_integrity(&updated_rt).await?;
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);

    Ok(DbEncryptionMigrationReportDto {
        migrated_from_plaintext,
        pages_encrypted: total_pages,
        total_pages,
        integrity_ok,
        duration_ms,
    })
}

/// Unlocks an encrypted local database using a 64-hex Keychain key or a text recovery passphrase
/// derived via `Argon2id` (`Version::V0x13`, `m >= 32_768 KiB`, `t >= 2`, `p = 1`) bound to the
/// `.keymeta` salt (`US-032`, `SEC-G4-M01`).
pub async fn unlock_encrypted_db(
    recovery_passphrase: Option<String>,
) -> Result<DbEncryptionStatusDto, CoreError> {
    let key_hex = resolve_unlock_key_hex(recovery_passphrase).await?;
    let _ = reopen_runtime_with_encryption_key(key_hex).await?;
    get_local_db_encryption_status().await
}

/// Derives a 64-hex (32-byte) database unlock key from a recovery passphrase and `.keymeta` salt
/// using `Argon2id` (`m = 32_768 KiB`, `t = 2`, `p = 1`), zeroizing intermediate buffers.
pub(super) fn derive_db_recovery_key_hex(
    passphrase: &SecretString,
    salt: &[u8; KEYMETA_SALT_LEN],
) -> Result<SecretString, CoreError> {
    let params = Params::new(
        DB_RECOVERY_ARGON2_M_COST_KIB,
        DB_RECOVERY_ARGON2_T_COST,
        DB_RECOVERY_ARGON2_P_COST,
        Some(32),
    )
    .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut raw_key = [0_u8; 32];
    argon2
        .hash_password_into(passphrase.expose().as_bytes(), salt, &mut raw_key)
        .map_err(|_| {
            raw_key.zeroize();
            CoreError::from_code(CoreErrorCode::Internal)
        })?;
    let encoded = hex::encode(raw_key);
    raw_key.zeroize();
    Ok(SecretString::new(encoded))
}

async fn resolve_unlock_key_hex(
    mut recovery_passphrase: Option<String>,
) -> Result<String, CoreError> {
    let (db_path, stored_fallback) = {
        let rt = get_runtime()?;
        let db_path = PathBuf::from(&rt.config().db_dir_path).join("chat_core.db");
        let stored = rt
            .read_secret(KEY_LOCAL_DB_MASTER_HEX)?
            .or_else(|| rt.phase4().db_key_hex());
        (db_path, stored)
    };

    let Some(mut raw) = recovery_passphrase.take() else {
        return stored_fallback
            .map(|s| s.expose().to_owned())
            .ok_or_else(|| CoreError::from_code(CoreErrorCode::Unauthenticated));
    };
    let trimmed = raw.trim().to_owned();
    raw.zeroize();
    if trimmed.is_empty() {
        return stored_fallback
            .map(|s| s.expose().to_owned())
            .ok_or_else(|| CoreError::from_code(CoreErrorCode::Unauthenticated));
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(trimmed);
    }

    let pass_secret = SecretString::new(trimmed);
    let derived = tokio::task::spawn_blocking(move || {
        let salt = read_keymeta_salt(&db_path)?;
        derive_db_recovery_key_hex(&pass_secret, &salt)
    })
    .await
    .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))??;
    Ok(derived.expose().to_owned())
}

/// Runs `PRAGMA integrity_check` on the local `SQLite` database (`US-032`).
pub async fn verify_local_db_integrity() -> Result<bool, CoreError> {
    let rt = get_runtime()?;
    let (pages, ok) = inspect_db_pages_and_integrity(&rt).await?;
    record_sqlite_health_telemetry(&rt, u32::from(!ok), pages.saturating_mul(4_096), None);
    Ok(ok)
}

/// Checks available disk space against `< 50 MiB` (`52_428_800` B); if low, automatically evicts
/// oldest LRU temporary media/thumbnails while preserving 100% of text messages (`US-031` AC#3).
pub async fn check_storage_pressure(
    available_bytes: u64,
) -> Result<StoragePressureReportDto, CoreError> {
    let rt = get_runtime()?;
    let policy = LowDiskPolicy::default();
    let warning = evict_lru_media_if_low_disk(rt.storage(), available_bytes, policy).await?;
    let remaining_cache_bytes = sum_ready_media_cache_bytes(&rt).await.unwrap_or(0);

    let (after_bytes, freed_bytes, low_active) = match warning {
        Some(w) => (w.available_bytes_after, w.freed_bytes, w.still_low),
        None => (
            available_bytes,
            0,
            available_bytes < LOW_DISK_THRESHOLD_BYTES,
        ),
    };
    rt.phase4()
        .set_storage_pressure_stats(after_bytes, freed_bytes);
    seed_disk_probe_cache(&rt, after_bytes);
    if freed_bytes > 0 {
        record_low_storage_eviction_telemetry(&rt);
    }

    Ok(StoragePressureReportDto {
        available_bytes: after_bytes,
        threshold_bytes: LOW_DISK_THRESHOLD_BYTES,
        low_storage_active: low_active,
        freed_bytes,
        remaining_cache_bytes,
        text_messages_preserved: true,
    })
}

/// Returns current storage health by probing real OS free space (`15s` cache), automatically
/// triggering `< 50 MiB` LRU media cache eviction when low (`HRK-G3-P4-02`, `US-031` AC#3).
pub async fn get_storage_health() -> Result<StoragePressureReportDto, CoreError> {
    let rt = get_runtime()?;
    let (available_bytes, freed_bytes, low_storage_active) =
        probe_and_evict_if_low_disk(&rt).await?;
    let remaining_cache_bytes = sum_ready_media_cache_bytes(&rt).await.unwrap_or(0);

    Ok(StoragePressureReportDto {
        available_bytes,
        threshold_bytes: LOW_DISK_THRESHOLD_BYTES,
        low_storage_active,
        freed_bytes,
        remaining_cache_bytes,
        text_messages_preserved: true,
    })
}

/// Manually evicts LRU cached media/thumbnails and returns updated storage health (`US-031` AC#3).
pub async fn evict_media_cache_for_low_storage() -> Result<StoragePressureReportDto, CoreError> {
    let rt = get_runtime()?;
    let before = rt.phase4().available_bytes();
    let probe_bytes = before.min(LOW_DISK_THRESHOLD_BYTES.saturating_sub(1));
    let policy = LowDiskPolicy::default();
    let warning = evict_lru_media_if_low_disk(rt.storage(), probe_bytes, policy).await?;
    let freed_bytes = warning.map_or(0, |w| w.freed_bytes);
    let after_bytes = before.saturating_add(freed_bytes);
    let remaining_cache_bytes = sum_ready_media_cache_bytes(&rt).await.unwrap_or(0);

    rt.phase4()
        .set_storage_pressure_stats(after_bytes, freed_bytes);
    seed_disk_probe_cache(&rt, after_bytes);
    if freed_bytes > 0 {
        record_low_storage_eviction_telemetry(&rt);
    }

    Ok(StoragePressureReportDto {
        available_bytes: after_bytes,
        threshold_bytes: LOW_DISK_THRESHOLD_BYTES,
        low_storage_active: after_bytes < LOW_DISK_THRESHOLD_BYTES,
        freed_bytes,
        remaining_cache_bytes,
        text_messages_preserved: true,
    })
}

fn seed_disk_probe_cache(rt: &CoreRuntime, available_bytes: u64) {
    let mut cur = PathBuf::from(&rt.config().media_cache_dir_path);
    while !cur.exists() {
        if !cur.pop() {
            break;
        }
    }
    let resolved = std::fs::canonicalize(&cur).unwrap_or(cur);
    let normalized = resolved
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .map_or(resolved.clone(), PathBuf::from);
    rt.phase4()
        .disk_probe()
        .seed_cached(normalized, available_bytes);
}

fn resolve_or_generate_db_key(
    rt: &CoreRuntime,
    supplied_hex: Option<String>,
) -> Result<String, CoreError> {
    if let Some(raw) = supplied_hex {
        let trimmed = raw.trim();
        let _ = MasterDbKey::from_hex(trimmed)?;
        let secret = SecretString::new(trimmed.to_owned());
        let _ = rt.store_secret(KEY_LOCAL_DB_MASTER_HEX, &secret);
        return Ok(trimmed.to_owned());
    }
    if let Some(existing) = rt.phase4().db_key_hex() {
        return Ok(existing.expose().to_owned());
    }
    if let Ok(Some(stored)) = rt.read_secret(KEY_LOCAL_DB_MASTER_HEX) {
        return Ok(stored.expose().to_owned());
    }
    let generated = MasterDbKey::generate_random_hex()?;
    let _ = rt.store_secret(KEY_LOCAL_DB_MASTER_HEX, &generated);
    Ok(generated.expose().to_owned())
}

async fn count_local_messages(rt: &CoreRuntime) -> Result<u64, CoreError> {
    let count = rt
        .storage()
        .reader()
        .execute(|conn| {
            let n: i64 = conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
            Ok(u64::try_from(n.max(0)).unwrap_or(0))
        })
        .await?;
    Ok(count)
}

async fn sum_ready_media_cache_bytes(rt: &CoreRuntime) -> Result<u64, CoreError> {
    let total = rt
        .storage()
        .reader()
        .execute(|conn| {
            let n: i64 = conn.query_row(
                "SELECT COALESCE(SUM(size_bytes), 0) FROM media_cache WHERE download_status = 'READY'",
                [],
                |r| r.get(0),
            )?;
            Ok(u64::try_from(n.max(0)).unwrap_or(0))
        })
        .await?;
    Ok(total)
}

async fn inspect_db_pages_and_integrity(rt: &CoreRuntime) -> Result<(u64, bool), CoreError> {
    let res = rt
        .storage()
        .reader()
        .execute(|conn| {
            let pages: i64 = conn.pragma_query_value(None, "page_count", |r| r.get(0))?;
            let status: String = conn.pragma_query_value(None, "integrity_check", |r| r.get(0))?;
            Ok((
                u64::try_from(pages.max(0)).unwrap_or(0),
                status.eq_ignore_ascii_case("ok"),
            ))
        })
        .await?;
    Ok(res)
}

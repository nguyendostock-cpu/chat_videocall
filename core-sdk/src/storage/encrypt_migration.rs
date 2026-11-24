//! Atomic Encrypt-in-Place migration from GĐ1–GĐ3 plaintext `SQLite` databases to the
//! Phase 4 Pure-Rust Encrypting VFS (`ADR-010`, `US-032`, `database-design.md` §2.1).

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use zeroize::Zeroize;

use crate::storage::encrypted_vfs::{ENCRYPTED_VFS_NAME, ensure_encrypted_vfs_registered};
use crate::storage::vfs_crypto::{
    FileCipherKey, FileRole, MasterDbKey, keymeta_path_for, register_db_key, unregister_db_key,
    write_new_keymeta,
};
use crate::storage::{DbConnectionFactory, StorageError, fts_vi};

/// Streaming I/O chunk size (`64 KiB`) so Encrypt-in-Place never loads the full DB into RAM.
const STREAM_COPY_CHUNK_BYTES: usize = 64 * 1024;

/// Migrates an existing plaintext `SQLite` database at `db_path` to an encrypted database
/// using `chat_chacha20_vfs` + `.keymeta` AEAD sidecar.
///
/// Crash-safe: runs `PRAGMA wal_checkpoint(TRUNCATE)` first, streams ciphertext into a staging
/// file, verifies `PRAGMA integrity_check` via `chat_chacha20_vfs`, and only then swaps files.
pub(crate) fn encrypt_plaintext_db_in_place(
    db_path: &Path,
    master_key: &MasterDbKey,
) -> Result<(), StorageError> {
    ensure_encrypted_vfs_registered()?;

    let tmp_db = sidecar_suffix_path(db_path, ".enc.tmp");
    cleanup_temp_artifacts(&tmp_db);

    let result = run_migration_steps(db_path, &tmp_db, master_key);
    unregister_db_key(&tmp_db);
    if result.is_err() {
        cleanup_temp_artifacts(&tmp_db);
    }
    result
}

fn run_migration_steps(
    db_path: &Path,
    tmp_db: &Path,
    master_key: &MasterDbKey,
) -> Result<(), StorageError> {
    checkpoint_and_quiesce_plaintext(db_path)?;

    let tmp_salt = write_new_keymeta(tmp_db, master_key)?;
    let main_cipher = FileCipherKey::derive(master_key, &tmp_salt, FileRole::MainDb)?;
    stream_encrypt_file(db_path, tmp_db, &main_cipher)?;

    register_db_key(tmp_db, master_key, &tmp_salt)?;
    verify_encrypted_temp_db(tmp_db)?;
    swap_encrypted_files_atomically(db_path, tmp_db)
}

fn checkpoint_and_quiesce_plaintext(db_path: &Path) -> Result<(), StorageError> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.pragma_update(None, "mmap_size", 0_i64)?;
    fts_vi::register_vi_norm_tokenizer(&conn)?;
    // Fold all WAL frames into the main DB file and exit WAL mode cleanly before streaming copy.
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode = DELETE;")?;
    drop(conn);
    Ok(())
}

fn stream_encrypt_file(
    src_path: &Path,
    dst_path: &Path,
    cipher: &FileCipherKey,
) -> Result<(), StorageError> {
    let mut src = File::open(src_path)?;
    let mut dst = File::create(dst_path)?;
    let mut buf = vec![0_u8; STREAM_COPY_CHUNK_BYTES];
    let mut offset = 0_u64;

    loop {
        let read_n = src.read(&mut buf)?;
        if read_n == 0 {
            break;
        }
        if let Some(chunk) = buf.get_mut(..read_n) {
            cipher.apply_xor(offset, chunk);
            dst.write_all(chunk)?;
        }
        offset = offset.saturating_add(u64::try_from(read_n).unwrap_or(0));
    }

    buf.zeroize();
    dst.sync_all()?;
    Ok(())
}

fn verify_encrypted_temp_db(tmp_db: &Path) -> Result<(), StorageError> {
    if DbConnectionFactory::is_plaintext_sqlite_header(tmp_db)? {
        return Err(StorageError::Encryption(
            "encrypt-in-place verification failed: output still has plaintext SQLite header"
                .to_owned(),
        ));
    }

    let check_conn = Connection::open_with_flags_and_vfs(
        tmp_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ENCRYPTED_VFS_NAME,
    )?;
    check_conn.pragma_update(None, "mmap_size", 0_i64)?;
    fts_vi::register_vi_norm_tokenizer(&check_conn)?;
    let status: String = check_conn.pragma_query_value(None, "integrity_check", |r| r.get(0))?;
    if !status.eq_ignore_ascii_case("ok") {
        return Err(StorageError::Encryption(format!(
            "encrypt-in-place integrity_check failed: {status}"
        )));
    }
    Ok(())
}

fn swap_encrypted_files_atomically(db_path: &Path, tmp_db: &Path) -> Result<(), StorageError> {
    remove_if_exists(&sidecar_suffix_path(db_path, "-wal"))?;
    remove_if_exists(&sidecar_suffix_path(db_path, "-shm"))?;
    remove_if_exists(&sidecar_suffix_path(tmp_db, "-wal"))?;
    remove_if_exists(&sidecar_suffix_path(tmp_db, "-shm"))?;

    let tmp_meta = keymeta_path_for(tmp_db);
    let dst_meta = keymeta_path_for(db_path);
    fs::rename(&tmp_meta, &dst_meta)?;
    fs::rename(tmp_db, db_path)?;
    Ok(())
}

fn sidecar_suffix_path(base: &Path, suffix: &str) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn cleanup_temp_artifacts(tmp_db: &Path) {
    let _ = remove_if_exists(tmp_db);
    let _ = remove_if_exists(&keymeta_path_for(tmp_db));
    let _ = remove_if_exists(&sidecar_suffix_path(tmp_db, "-wal"));
    let _ = remove_if_exists(&sidecar_suffix_path(tmp_db, "-shm"));
}

fn remove_if_exists(path: &Path) -> Result<(), StorageError> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

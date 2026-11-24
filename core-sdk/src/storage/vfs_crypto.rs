//! Safe-Rust `ChaCha20` + `HKDF-SHA256` per-file stream cipher and path-keyed registry
//! for the Phase 4 Pure-Rust Encrypting `SQLite` VFS (`ADR-010`, `US-032`).

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use chacha20::ChaCha20Rng;
use chacha20::rand_core::{SeedableRng, TryRng};
use hkdf::Hkdf;
use ring::rand::{SecureRandom, SystemRandom};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::secrets::SecretString;
use crate::storage::StorageError;

pub use crate::storage::vfs_keymeta::{
    KEYMETA_EXTENSION, KEYMETA_MAGIC, KEYMETA_SALT_LEN, KEYMETA_VERSION, ensure_keymeta,
    keymeta_path_for, read_keymeta_salt, verify_keymeta, write_new_keymeta,
};

/// Registered `SQLite` VFS name for transparent byte-exact encryption (`ADR-010`).
pub const ENCRYPTED_VFS_NAME: &str = "chat_chacha20_vfs";

/// Mandatory `SQLite` page size in bytes when using [`ENCRYPTED_VFS_NAME`].
pub const ENCRYPTED_VFS_PAGE_SIZE: usize = 4096;

/// `SQLite` file domain encrypted by [`ENCRYPTED_VFS_NAME`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRole {
    /// Main database file (`SQLITE_OPEN_MAIN_DB`).
    MainDb,
    /// Write-Ahead Log file (`SQLITE_OPEN_WAL`).
    Wal,
    /// Rollback journal file (`SQLITE_OPEN_MAIN_JOURNAL`).
    MainJournal,
}

impl FileRole {
    /// Maps `SQLite` `xOpen` flags to the encrypted file domain (or `None` for transient files).
    #[must_use]
    pub const fn from_open_flags(flags: i32) -> Option<Self> {
        if (flags & rusqlite::ffi::SQLITE_OPEN_MAIN_DB) != 0 {
            Some(Self::MainDb)
        } else if (flags & rusqlite::ffi::SQLITE_OPEN_WAL) != 0 {
            Some(Self::Wal)
        } else if (flags & rusqlite::ffi::SQLITE_OPEN_MAIN_JOURNAL) != 0 {
            Some(Self::MainJournal)
        } else {
            None
        }
    }

    const fn hkdf_info(self) -> &'static [u8] {
        match self {
            Self::MainDb => b"chat-vfs-v1|main",
            Self::Wal => b"chat-vfs-v1|wal",
            Self::MainJournal => b"chat-vfs-v1|journal",
        }
    }
}

/// 256-bit master database encryption key (zeroized on drop, redacted in `Debug`).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct MasterDbKey([u8; 32]);

impl fmt::Debug for MasterDbKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MasterDbKey([REDACTED])")
    }
}

impl MasterDbKey {
    /// Parses a 64-character hexadecimal string into a 32-byte [`MasterDbKey`].
    pub fn from_hex(raw_hex: &str) -> Result<Self, StorageError> {
        if raw_hex.len() != 64 || !raw_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(StorageError::InvalidInput(
                "encrypted-db key must be exactly 64 hex characters (32 bytes)".to_owned(),
            ));
        }
        let mut decoded = hex::decode(raw_hex).map_err(|err| {
            StorageError::InvalidInput(format!("invalid hex encryption key: {err}"))
        })?;
        let mut key = [0_u8; 32];
        if decoded.len() != 32 {
            decoded.zeroize();
            return Err(StorageError::InvalidInput(
                "encrypted-db key must decode to 32 bytes".to_owned(),
            ));
        }
        key.copy_from_slice(&decoded);
        decoded.zeroize();
        Ok(Self(key))
    }

    /// Generates a fresh 256-bit random key encoded as 64 lowercase hex characters.
    pub fn generate_random_hex() -> Result<SecretString, StorageError> {
        let rng = SystemRandom::new();
        let mut bytes = [0_u8; 32];
        rng.fill(&mut bytes)
            .map_err(|_| StorageError::Encryption("CSPRNG failed to generate DB key".to_owned()))?;
        let encoded = hex::encode(bytes);
        bytes.zeroize();
        Ok(SecretString::new(encoded))
    }

    pub(crate) const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Derived per-file `ChaCha20` stream cipher key + 64-bit stream ID (zeroized on drop).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct FileCipherKey {
    key: [u8; 32],
    stream_id: u64,
}

impl fmt::Debug for FileCipherKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FileCipherKey([REDACTED])")
    }
}

impl FileCipherKey {
    /// Derives a domain-separated [`FileCipherKey`] via `HKDF-SHA256`.
    pub fn derive(
        master: &MasterDbKey,
        salt: &[u8; KEYMETA_SALT_LEN],
        role: FileRole,
    ) -> Result<Self, StorageError> {
        let hkdf = Hkdf::<Sha256>::new(Some(salt), master.as_bytes());
        let mut okm = [0_u8; 40];
        hkdf.expand(role.hkdf_info(), &mut okm).map_err(|_| {
            StorageError::Encryption("HKDF expand failed for VFS file key".to_owned())
        })?;

        let mut key = [0_u8; 32];
        let mut stream_bytes = [0_u8; 8];
        if let (Some(k_src), Some(s_src)) = (okm.get(0..32), okm.get(32..40)) {
            key.copy_from_slice(k_src);
            stream_bytes.copy_from_slice(s_src);
        }
        okm.zeroize();

        Ok(Self {
            key,
            stream_id: u64::from_le_bytes(stream_bytes),
        })
    }

    /// XORs `buf` in-place with the exact `ChaCha20` keystream starting at `byte_offset`
    /// (`block_pos = byte_offset / 64`, intra-block offset `byte_offset % 64`).
    pub fn apply_xor(&self, byte_offset: u64, buf: &mut [u8]) {
        if buf.is_empty() {
            return;
        }
        let mut rng = ChaCha20Rng::from_seed(self.key);
        rng.set_stream(self.stream_id);
        rng.set_block_pos(byte_offset / 64);

        let mut intra = usize::try_from(byte_offset % 64).unwrap_or(0);
        let mut block = [0_u8; 64];
        let mut cursor = 0_usize;

        while cursor < buf.len() {
            let _ = rng.try_fill_bytes(&mut block);
            let avail = 64_usize.saturating_sub(intra);
            let take = (buf.len() - cursor).min(avail);
            if let (Some(dst), Some(ks)) = (
                buf.get_mut(cursor..cursor + take),
                block.get(intra..intra + take),
            ) {
                for (d, k) in dst.iter_mut().zip(ks.iter()) {
                    *d ^= *k;
                }
            }
            cursor += take;
            intra = 0;
        }
        block.zeroize();
    }
}

#[derive(Clone)]
struct DbKeyEntry {
    main_db: FileCipherKey,
    wal: FileCipherKey,
    main_journal: FileCipherKey,
}

impl DbKeyEntry {
    fn key_for(&self, role: FileRole) -> FileCipherKey {
        match role {
            FileRole::MainDb => self.main_db.clone(),
            FileRole::Wal => self.wal.clone(),
            FileRole::MainJournal => self.main_journal.clone(),
        }
    }
}

static KEY_REGISTRY: OnceLock<RwLock<HashMap<String, DbKeyEntry>>> = OnceLock::new();

fn registry() -> &'static RwLock<HashMap<String, DbKeyEntry>> {
    KEY_REGISTRY.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Registers derived `MAIN_DB`/`WAL`/`MAIN_JOURNAL` cipher keys for `db_path`.
pub fn register_db_key(
    db_path: &Path,
    master: &MasterDbKey,
    salt: &[u8; KEYMETA_SALT_LEN],
) -> Result<(), StorageError> {
    let entry = DbKeyEntry {
        main_db: FileCipherKey::derive(master, salt, FileRole::MainDb)?,
        wal: FileCipherKey::derive(master, salt, FileRole::Wal)?,
        main_journal: FileCipherKey::derive(master, salt, FileRole::MainJournal)?,
    };
    let norm = normalize_db_key_path(db_path);
    let mut guard = registry()
        .write()
        .map_err(|_| StorageError::Encryption("VFS key registry lock poisoned".to_owned()))?;
    guard.insert(norm, entry);
    Ok(())
}

/// Removes a registered database key entry from memory.
pub fn unregister_db_key(db_path: &Path) {
    let norm = normalize_db_key_path(db_path);
    if let Ok(mut guard) = registry().write() {
        guard.remove(&norm);
    }
}

/// Looks up the active [`FileCipherKey`] for a `SQLite` filename opened by `xOpen`.
#[must_use]
pub fn lookup_file_cipher(file_path: &str, role: FileRole) -> Option<FileCipherKey> {
    let base_str = match role {
        FileRole::MainDb => file_path,
        FileRole::Wal => file_path.strip_suffix("-wal").unwrap_or(file_path),
        FileRole::MainJournal => file_path.strip_suffix("-journal").unwrap_or(file_path),
    };
    let norm = normalize_db_key_path(Path::new(base_str));
    let guard = registry().read().ok()?;
    guard.get(&norm).map(|entry| entry.key_for(role))
}

/// Computes the byte prefix `[0..valid_len)` that was actually read from disk on a
/// `SQLITE_IOERR_SHORT_READ`, leaving `[valid_len..buf.len())` zero-filled.
pub(crate) fn decrypt_short_read_buf(
    cipher: &FileCipherKey,
    ofst: u64,
    file_size_opt: Option<i64>,
    buf: &mut [u8],
) {
    let valid_len = match file_size_opt {
        Some(fsize) if fsize > 0 => {
            let avail = u64::try_from(fsize).unwrap_or(0).saturating_sub(ofst);
            usize::try_from(avail).unwrap_or(usize::MAX).min(buf.len())
        }
        _ => 0,
    };
    if let Some(valid) = buf.get_mut(..valid_len) {
        cipher.apply_xor(ofst, valid);
    }
    if let Some(tail) = buf.get_mut(valid_len..) {
        tail.fill(0);
    }
}

/// Encrypts `src` into a zeroized stack (`<= 4096B`) or heap scratch buffer and passes the
/// ciphertext slice to `write_cb` so caller-owned `SQLite` page buffers are never mutated.
pub(crate) fn encrypt_with_scratch<R, F>(
    cipher: &FileCipherKey,
    ofst: u64,
    src: &[u8],
    write_cb: F,
) -> R
where
    F: FnOnce(&[u8]) -> R,
{
    if src.len() <= ENCRYPTED_VFS_PAGE_SIZE {
        let mut stack = [0_u8; ENCRYPTED_VFS_PAGE_SIZE];
        let len = src.len();
        if let Some(dst) = stack.get_mut(..len) {
            dst.copy_from_slice(src);
            cipher.apply_xor(ofst, dst);
        }
        let res = write_cb(stack.get(..len).unwrap_or(&[]));
        stack.zeroize();
        return res;
    }
    let mut heap = src.to_vec();
    cipher.apply_xor(ofst, &mut heap);
    let res = write_cb(&heap);
    heap.zeroize();
    res
}

fn normalize_db_key_path(path: &Path) -> String {
    let resolved = resolve_abs_path(path);
    let raw = resolved.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if cfg!(windows) {
        stripped.replace('/', "\\").to_ascii_lowercase()
    } else {
        stripped.to_owned()
    }
}

fn resolve_abs_path(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && !parent.as_os_str().is_empty()
        && let Ok(canon_parent) = fs::canonicalize(parent)
    {
        return canon_parent.join(name);
    }
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
    }
}

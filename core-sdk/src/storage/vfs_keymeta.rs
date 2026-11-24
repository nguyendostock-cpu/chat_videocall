//! AEAD-authenticated `.keymeta` sidecar (`CHDBV1\0\0` + 16-byte salt + `CHACHA20_POLY1305`
//! key verification tag) for the Pure-Rust Encrypting `SQLite` VFS (`ADR-010`, `US-032`).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use hkdf::Hkdf;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::Sha256;
use zeroize::Zeroize;

use crate::storage::StorageError;
use crate::storage::vfs_crypto::{ENCRYPTED_VFS_PAGE_SIZE, MasterDbKey};

/// 8-byte magic header for the AEAD-authenticated `.keymeta` sidecar file.
pub const KEYMETA_MAGIC: [u8; 8] = *b"CHDBV1\0\0";

/// Current `.keymeta` sidecar format version.
pub const KEYMETA_VERSION: u32 = 1;

/// Sidecar filename suffix stored beside the encrypted `SQLite` database.
pub const KEYMETA_EXTENSION: &str = "keymeta";

/// Random salt length stored inside `.keymeta` (16 bytes).
pub const KEYMETA_SALT_LEN: usize = 16;

const KEYMETA_NONCE_LEN: usize = 12;
const KEYMETA_CANARY: &[u8; 16] = b"CHATDB-CANARY-V1";
const KEYMETA_TOTAL_BYTES: usize = 76;
const HKDF_INFO_KEYMETA: &[u8] = b"chat-vfs-v1|keymeta";

/// Returns the `.keymeta` sidecar path for `db_path` (e.g. `chat_core.db.keymeta`).
#[must_use]
pub fn keymeta_path_for(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(".");
    os.push(KEYMETA_EXTENSION);
    PathBuf::from(os)
}

/// Creates a brand-new AEAD-authenticated `.keymeta` sidecar atomically on disk.
pub fn write_new_keymeta(
    db_path: &Path,
    master: &MasterDbKey,
) -> Result<[u8; KEYMETA_SALT_LEN], StorageError> {
    let rng = SystemRandom::new();
    let mut salt = [0_u8; KEYMETA_SALT_LEN];
    let mut nonce_bytes = [0_u8; KEYMETA_NONCE_LEN];
    rng.fill(&mut salt)
        .map_err(|_| StorageError::Encryption("CSPRNG failed for keymeta salt".to_owned()))?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| StorageError::Encryption("CSPRNG failed for keymeta nonce".to_owned()))?;

    let mut header = [0_u8; 32];
    header[0..8].copy_from_slice(&KEYMETA_MAGIC);
    header[8..12].copy_from_slice(&KEYMETA_VERSION.to_le_bytes());
    let page_u32 = u32::try_from(ENCRYPTED_VFS_PAGE_SIZE).unwrap_or(4096);
    header[12..16].copy_from_slice(&page_u32.to_le_bytes());
    header[16..32].copy_from_slice(&salt);

    let aead_key = derive_keymeta_aead_key(master, &salt)?;
    let mut in_out = KEYMETA_CANARY.to_vec();
    aead_key
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(&header),
            &mut in_out,
        )
        .map_err(|_| StorageError::Encryption("AEAD seal failed for .keymeta".to_owned()))?;

    let mut blob = Vec::with_capacity(KEYMETA_TOTAL_BYTES);
    blob.extend_from_slice(&header);
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&in_out);

    let meta_path = keymeta_path_for(db_path);
    write_atomic_sidecar(&meta_path, &blob)?;
    Ok(salt)
}

/// Reads and authenticates an existing `.keymeta` sidecar against `master`, failing closed on
/// wrong key, bad magic/version, or any tampered byte.
pub fn verify_keymeta(
    db_path: &Path,
    master: &MasterDbKey,
) -> Result<[u8; KEYMETA_SALT_LEN], StorageError> {
    let meta_path = keymeta_path_for(db_path);
    let raw = fs::read(&meta_path).map_err(|err| {
        StorageError::Encryption(format!(
            "failed to read keymeta sidecar {}: {err}",
            meta_path.display()
        ))
    })?;
    if raw.len() != KEYMETA_TOTAL_BYTES {
        return Err(StorageError::Encryption(
            "corrupted .keymeta sidecar: unexpected length".to_owned(),
        ));
    }

    let (header, rest) = raw.split_at(32);
    let (nonce_slice, sealed_slice) = rest.split_at(KEYMETA_NONCE_LEN);
    validate_keymeta_header(header)?;

    let mut salt = [0_u8; KEYMETA_SALT_LEN];
    if let Some(salt_src) = header.get(16..32) {
        salt.copy_from_slice(salt_src);
    }
    let mut nonce_bytes = [0_u8; KEYMETA_NONCE_LEN];
    nonce_bytes.copy_from_slice(nonce_slice);

    let aead_key = derive_keymeta_aead_key(master, &salt)?;
    let mut buf = sealed_slice.to_vec();
    let plaintext = aead_key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(header),
            &mut buf,
        )
        .map_err(|_| {
            StorageError::Encryption("wrong encryption key or tampered .keymeta sidecar".to_owned())
        })?;

    if plaintext != KEYMETA_CANARY {
        return Err(StorageError::Encryption(
            "keymeta verification canary mismatch".to_owned(),
        ));
    }
    Ok(salt)
}

/// Reads the 16-byte random salt from an existing `.keymeta` sidecar header after validating
/// magic, version, and page size (used to salt `Argon2id` recovery passphrase derivation).
pub fn read_keymeta_salt(db_path: &Path) -> Result<[u8; KEYMETA_SALT_LEN], StorageError> {
    let meta_path = keymeta_path_for(db_path);
    let raw = fs::read(&meta_path).map_err(|err| {
        StorageError::Encryption(format!(
            "failed to read keymeta sidecar {}: {err}",
            meta_path.display()
        ))
    })?;
    if raw.len() != KEYMETA_TOTAL_BYTES {
        return Err(StorageError::Encryption(
            "corrupted .keymeta sidecar: unexpected length".to_owned(),
        ));
    }
    let header = raw.get(0..32).ok_or_else(|| {
        StorageError::Encryption("corrupted .keymeta sidecar: missing header".to_owned())
    })?;
    validate_keymeta_header(header)?;
    let mut salt = [0_u8; KEYMETA_SALT_LEN];
    if let Some(salt_src) = header.get(16..32) {
        salt.copy_from_slice(salt_src);
    }
    Ok(salt)
}

/// Verifies `.keymeta` if present, or initializes one for a fresh/empty database file.
///
/// Fails closed if a non-empty database exists without its `.keymeta` sidecar.
pub fn ensure_keymeta(
    db_path: &Path,
    master: &MasterDbKey,
) -> Result<[u8; KEYMETA_SALT_LEN], StorageError> {
    if keymeta_path_for(db_path).exists() {
        return verify_keymeta(db_path, master);
    }
    if db_path.exists() && fs::metadata(db_path)?.len() > 0 {
        return Err(StorageError::Encryption(
            "missing .keymeta sidecar for existing non-empty database".to_owned(),
        ));
    }
    write_new_keymeta(db_path, master)
}

fn derive_keymeta_aead_key(
    master: &MasterDbKey,
    salt: &[u8; KEYMETA_SALT_LEN],
) -> Result<LessSafeKey, StorageError> {
    let hkdf = Hkdf::<Sha256>::new(Some(salt), master.as_bytes());
    let mut raw = [0_u8; 32];
    hkdf.expand(HKDF_INFO_KEYMETA, &mut raw).map_err(|_| {
        StorageError::Encryption("HKDF expand failed for .keymeta AEAD key".to_owned())
    })?;
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, &raw).map_err(|_| {
        raw.zeroize();
        StorageError::Encryption("failed to initialize CHACHA20_POLY1305 key".to_owned())
    })?;
    raw.zeroize();
    Ok(LessSafeKey::new(unbound))
}

fn validate_keymeta_header(header: &[u8]) -> Result<(), StorageError> {
    if header.get(0..8) != Some(&KEYMETA_MAGIC[..]) {
        return Err(StorageError::Encryption(
            "invalid .keymeta magic header".to_owned(),
        ));
    }
    let version = header
        .get(8..12)
        .and_then(|s| <[u8; 4]>::try_from(s).ok())
        .map_or(0, u32::from_le_bytes);
    if version != KEYMETA_VERSION {
        return Err(StorageError::Encryption(format!(
            "unsupported .keymeta version {version}"
        )));
    }
    let page_size = header
        .get(12..16)
        .and_then(|s| <[u8; 4]>::try_from(s).ok())
        .map_or(0, u32::from_le_bytes);
    if usize::try_from(page_size).ok() != Some(ENCRYPTED_VFS_PAGE_SIZE) {
        return Err(StorageError::Encryption(format!(
            "unsupported .keymeta page_size {page_size}"
        )));
    }
    Ok(())
}

fn write_atomic_sidecar(meta_path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    let mut tmp_os = meta_path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);

    let mut file = File::create(&tmp_path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
    }

    fs::rename(&tmp_path, meta_path)?;
    Ok(())
}

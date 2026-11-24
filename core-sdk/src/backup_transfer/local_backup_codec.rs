//! Binary header codec, `Argon2id` + `HKDF-SHA256` key derivation, and AEAD chunk metadata
//! for encrypted local backups (`US-032` AC#2, `ADR-010`).

use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use ring::aead::{CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use sha2::Sha256;
use zeroize::Zeroize;

use crate::secrets::SecretString;

use super::{BACKUP_CHUNK_SIZE_BYTES, BACKUP_FORMAT_VERSION, BackupTransferError};

pub(super) const BACKUP_FILE_MAGIC: &[u8; 8] = b"CHBKV1\0\0";
pub(super) const BACKUP_HEADER_BYTES: usize = 68;
pub(super) const SHA256_BYTES: usize = 32;
pub(super) const AEAD_TAG_BYTES: usize = 16;
const HKDF_INFO_BACKUP: &[u8] = b"chat-backup-aead-v1";
const MAX_CHUNKS_PER_ARCHIVE: u32 = 1_000_000;

/// Minimum `Argon2id` memory cost (`256 KiB`; permits `lightweight_for_tests`, blocks `0`).
pub(super) const MIN_BACKUP_ARGON2_M_COST_KIB: u32 = 256;
/// Hard ceiling on `Argon2id` memory cost from untrusted `.bak` headers (`256 MiB`, `SEC-G4-H02`).
pub(super) const MAX_BACKUP_ARGON2_M_COST_KIB: u32 = 262_144;
/// Minimum `Argon2id` time cost accepted.
pub(super) const MIN_BACKUP_ARGON2_T_COST: u32 = 1;
/// Hard ceiling on `Argon2id` time cost from untrusted `.bak` headers (`SEC-G4-H02`).
pub(super) const MAX_BACKUP_ARGON2_T_COST: u32 = 10;
/// Minimum `Argon2id` parallelism lanes accepted.
pub(super) const MIN_BACKUP_ARGON2_P_COST: u32 = 1;
/// Hard ceiling on `Argon2id` parallelism lanes from untrusted `.bak` headers (`SEC-G4-H02`).
pub(super) const MAX_BACKUP_ARGON2_P_COST: u32 = 4;

/// Argon2id KDF parameters stored in the backup archive header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupKdfParams {
    /// Memory cost in KiB (default `32_768` = 32 MiB per `ADR-001`/`ADR-010`).
    pub m_cost_kib: u32,
    /// Iteration count (default `2`).
    pub t_cost: u32,
    /// Parallelism lanes (default `1`).
    pub p_cost: u32,
}

impl Default for BackupKdfParams {
    fn default() -> Self {
        Self {
            m_cost_kib: 32_768,
            t_cost: 2,
            p_cost: 1,
        }
    }
}

impl BackupKdfParams {
    /// Lightweight Argon2id parameters strictly for fast unit tests.
    #[must_use]
    pub const fn lightweight_for_tests() -> Self {
        Self {
            m_cost_kib: 256,
            t_cost: 1,
            p_cost: 1,
        }
    }

    /// Validates `Argon2id` bounds before allocating memory or running KDF (`SEC-G4-H02`).
    pub fn validate(self) -> Result<(), BackupTransferError> {
        if !(MIN_BACKUP_ARGON2_M_COST_KIB..=MAX_BACKUP_ARGON2_M_COST_KIB).contains(&self.m_cost_kib)
        {
            return Err(BackupTransferError::InvalidInput(format!(
                "Argon2id m_cost_kib {} outside {MIN_BACKUP_ARGON2_M_COST_KIB}..={MAX_BACKUP_ARGON2_M_COST_KIB}",
                self.m_cost_kib
            )));
        }
        if !(MIN_BACKUP_ARGON2_T_COST..=MAX_BACKUP_ARGON2_T_COST).contains(&self.t_cost) {
            return Err(BackupTransferError::InvalidInput(format!(
                "Argon2id t_cost {} outside {MIN_BACKUP_ARGON2_T_COST}..={MAX_BACKUP_ARGON2_T_COST}",
                self.t_cost
            )));
        }
        if !(MIN_BACKUP_ARGON2_P_COST..=MAX_BACKUP_ARGON2_P_COST).contains(&self.p_cost) {
            return Err(BackupTransferError::InvalidInput(format!(
                "Argon2id p_cost {} outside {MIN_BACKUP_ARGON2_P_COST}..={MAX_BACKUP_ARGON2_P_COST}",
                self.p_cost
            )));
        }
        Ok(())
    }
}

pub(super) struct ParsedHeader {
    pub chunk_size: usize,
    pub kdf: BackupKdfParams,
    pub salt: [u8; 16],
    pub backup_id: [u8; 16],
    pub total_chunks: u32,
    pub plaintext_len: u64,
}

pub(super) fn derive_backup_aead_key(
    passphrase: &SecretString,
    salt: &[u8; 16],
    backup_id: &[u8; 16],
    kdf: BackupKdfParams,
) -> Result<LessSafeKey, BackupTransferError> {
    kdf.validate()?;
    let params = Params::new(kdf.m_cost_kib, kdf.t_cost, kdf.p_cost, Some(32)).map_err(|err| {
        BackupTransferError::InvalidInput(format!("invalid Argon2id params: {err}"))
    })?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);

    let mut raw_key = [0_u8; 32];
    argon2
        .hash_password_into(passphrase.expose().as_bytes(), salt, &mut raw_key)
        .map_err(|err| {
            raw_key.zeroize();
            BackupTransferError::AuthenticationFailed(format!("Argon2id KDF failed: {err}"))
        })?;

    let hkdf = Hkdf::<Sha256>::new(Some(backup_id), &raw_key);
    raw_key.zeroize();

    let mut subkey = [0_u8; 32];
    hkdf.expand(HKDF_INFO_BACKUP, &mut subkey).map_err(|_| {
        subkey.zeroize();
        BackupTransferError::AuthenticationFailed("HKDF expand failed for backup key".to_owned())
    })?;
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, &subkey).map_err(|_| {
        subkey.zeroize();
        BackupTransferError::AuthenticationFailed("failed to construct AEAD key".to_owned())
    })?;
    subkey.zeroize();
    Ok(LessSafeKey::new(unbound))
}

pub(super) fn encode_header(
    kdf: BackupKdfParams,
    salt: &[u8; 16],
    backup_id: &[u8; 16],
    total_chunks: u32,
    plaintext_len: u64,
) -> [u8; BACKUP_HEADER_BYTES] {
    let mut hdr = [0_u8; BACKUP_HEADER_BYTES];
    hdr[0..8].copy_from_slice(BACKUP_FILE_MAGIC);
    hdr[8..12].copy_from_slice(&BACKUP_FORMAT_VERSION.to_le_bytes());
    let chunk_u32 = u32::try_from(BACKUP_CHUNK_SIZE_BYTES).unwrap_or(65_536);
    hdr[12..16].copy_from_slice(&chunk_u32.to_le_bytes());
    hdr[16..20].copy_from_slice(&kdf.m_cost_kib.to_le_bytes());
    hdr[20..24].copy_from_slice(&kdf.t_cost.to_le_bytes());
    hdr[24..28].copy_from_slice(&kdf.p_cost.to_le_bytes());
    hdr[28..44].copy_from_slice(salt);
    hdr[44..60].copy_from_slice(backup_id);
    hdr[60..64].copy_from_slice(&total_chunks.to_le_bytes());
    hdr[64..68].copy_from_slice(
        &u32::try_from(plaintext_len)
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    hdr
}

pub(super) fn parse_header(hdr: &[u8]) -> Result<ParsedHeader, BackupTransferError> {
    if hdr.len() != BACKUP_HEADER_BYTES || hdr.get(0..8) != Some(&BACKUP_FILE_MAGIC[..]) {
        return Err(BackupTransferError::IntegrityCheckFailed(
            "invalid backup header magic".to_owned(),
        ));
    }
    let version = read_u32_le(hdr, 8)?;
    if version != BACKUP_FORMAT_VERSION {
        return Err(BackupTransferError::InvalidInput(format!(
            "unsupported backup version {version}"
        )));
    }
    let chunk_size = usize::try_from(read_u32_le(hdr, 12)?).unwrap_or(0);
    if chunk_size == 0 || chunk_size > 1024 * 1024 {
        return Err(BackupTransferError::IntegrityCheckFailed(
            "invalid backup chunk size".to_owned(),
        ));
    }
    let kdf = BackupKdfParams {
        m_cost_kib: read_u32_le(hdr, 16)?,
        t_cost: read_u32_le(hdr, 20)?,
        p_cost: read_u32_le(hdr, 24)?,
    };
    kdf.validate()?;
    let mut salt = [0_u8; 16];
    let mut backup_id = [0_u8; 16];
    salt.copy_from_slice(hdr.get(28..44).unwrap_or(&[0_u8; 16]));
    backup_id.copy_from_slice(hdr.get(44..60).unwrap_or(&[0_u8; 16]));
    let total_chunks = read_u32_le(hdr, 60)?;
    if total_chunks == 0 || total_chunks > MAX_CHUNKS_PER_ARCHIVE {
        return Err(BackupTransferError::IntegrityCheckFailed(
            "invalid backup chunk count".to_owned(),
        ));
    }
    let plaintext_len = u64::from(read_u32_le(hdr, 64)?);

    Ok(ParsedHeader {
        chunk_size,
        kdf,
        salt,
        backup_id,
        total_chunks,
        plaintext_len,
    })
}

pub(super) fn chunk_nonce(chunk_idx: u32) -> Nonce {
    let mut bytes = [0_u8; 12];
    bytes[0..4].copy_from_slice(b"CHBK");
    bytes[4..12].copy_from_slice(&u64::from(chunk_idx).to_le_bytes());
    Nonce::assume_unique_for_key(bytes)
}

pub(super) fn build_chunk_aad(backup_id: &[u8; 16], chunk_idx: u32, total_chunks: u32) -> [u8; 25] {
    let mut aad = [0_u8; 25];
    aad[0..16].copy_from_slice(backup_id);
    aad[16..20].copy_from_slice(&chunk_idx.to_le_bytes());
    aad[20..24].copy_from_slice(&total_chunks.to_le_bytes());
    aad[24] = u8::from(chunk_idx + 1 == total_chunks);
    aad
}

fn read_u32_le(buf: &[u8], offset: usize) -> Result<u32, BackupTransferError> {
    let slice = buf.get(offset..offset + 4).ok_or_else(|| {
        BackupTransferError::IntegrityCheckFailed("header out of bounds".to_owned())
    })?;
    let arr: [u8; 4] = slice
        .try_into()
        .map_err(|_| BackupTransferError::IntegrityCheckFailed("header slice error".to_owned()))?;
    Ok(u32::from_le_bytes(arr))
}

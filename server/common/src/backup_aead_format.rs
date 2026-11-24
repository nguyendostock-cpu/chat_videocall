//! Header encoding, `Argon2id` + `HKDF-SHA256` key derivation, and framing helpers for
//! Pure-Rust AEAD backups (`SEC-G2-L03`, `ADR-010`, `0` OpenSSL).

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use ring::aead::{CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom as _, SystemRandom};
use sha2::Sha256;
use zeroize::Zeroize;

use crate::error::AppError;
use crate::security::Redacted;

/// 4-byte file magic identifying an AEAD-sealed backup stream.
pub const BACKUP_AEAD_MAGIC: [u8; 4] = *b"CBKP";
/// Current backup AEAD format version.
pub const BACKUP_AEAD_VERSION: u16 = 1;
/// Default plaintext chunk size (64 KiB, `api-design.md` §3.2 H).
pub const BACKUP_DEFAULT_CHUNK_BYTES: u32 = 64 * 1024;
/// Minimum allowed plaintext chunk size (4 KiB).
pub const BACKUP_MIN_CHUNK_BYTES: u32 = 4 * 1024;
/// Maximum allowed plaintext chunk size (1 MiB) to bound RAM on untrusted headers.
pub const BACKUP_MAX_CHUNK_BYTES: u32 = 1024 * 1024;

pub(crate) const HEADER_BYTES: usize = 46;
pub(crate) const AEAD_TAG_BYTES: usize = 16;

const SALT_BYTES: usize = 16;
const NONCE_PREFIX_BYTES: usize = 8;
const HKDF_INFO: &[u8] = b"chat-server-backup-aead-chacha20poly1305-v1";
const MIN_M_COST_KIB: u32 = 64;
const MAX_M_COST_KIB: u32 = 262_144;
const MIN_T_COST: u32 = 1;
const MAX_T_COST: u32 = 10;
const MIN_P_COST: u32 = 1;
const MAX_P_COST: u32 = 4;

/// Bounded `Argon2id` cost parameters embedded in the authenticated backup header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupKdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub chunk_size: u32,
}

impl BackupKdfParams {
    /// Production VPS-safe `Argon2id` defaults (`32 MiB`, `t=2`, `p=1`, `64 KiB` chunks).
    #[must_use]
    pub const fn production() -> Self {
        Self {
            m_cost_kib: 32_768,
            t_cost: 2,
            p_cost: 1,
            chunk_size: BACKUP_DEFAULT_CHUNK_BYTES,
        }
    }

    /// Lightweight deterministic-budget params for unit tests (`256 KiB`, `t=1`, `p=1`).
    #[must_use]
    pub const fn fast_for_tests() -> Self {
        Self {
            m_cost_kib: 256,
            t_cost: 1,
            p_cost: 1,
            chunk_size: BACKUP_DEFAULT_CHUNK_BYTES,
        }
    }

    /// Validates parameter ranges to prevent untrusted header memory/CPU `DoS`.
    pub fn validate(self) -> Result<(), AppError> {
        if !(MIN_M_COST_KIB..=MAX_M_COST_KIB).contains(&self.m_cost_kib) {
            return Err(invalid_err("backup Argon2id m_cost_kib out of bounds"));
        }
        if !(MIN_T_COST..=MAX_T_COST).contains(&self.t_cost) {
            return Err(invalid_err("backup Argon2id t_cost out of bounds"));
        }
        if !(MIN_P_COST..=MAX_P_COST).contains(&self.p_cost) {
            return Err(invalid_err("backup Argon2id p_cost out of bounds"));
        }
        if !(BACKUP_MIN_CHUNK_BYTES..=BACKUP_MAX_CHUNK_BYTES).contains(&self.chunk_size) {
            return Err(invalid_err("backup chunk_size out of bounds"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct BackupHeader {
    pub(crate) kdf: BackupKdfParams,
    pub(crate) salt: [u8; SALT_BYTES],
    pub(crate) nonce_prefix: [u8; NONCE_PREFIX_BYTES],
    pub(crate) raw: [u8; HEADER_BYTES],
}

pub(crate) fn generate_header(kdf: BackupKdfParams) -> Result<BackupHeader, AppError> {
    let rng = SystemRandom::new();
    let mut salt = [0_u8; SALT_BYTES];
    let mut nonce_prefix = [0_u8; NONCE_PREFIX_BYTES];
    rng.fill(&mut salt)
        .map_err(|_| invalid_err("CSPRNG failed generating backup salt"))?;
    rng.fill(&mut nonce_prefix)
        .map_err(|_| invalid_err("CSPRNG failed generating backup nonce prefix"))?;

    let mut raw = [0_u8; HEADER_BYTES];
    copy_into(&mut raw, 0, &BACKUP_AEAD_MAGIC)?;
    copy_into(&mut raw, 4, &BACKUP_AEAD_VERSION.to_be_bytes())?;
    copy_into(&mut raw, 6, &kdf.m_cost_kib.to_be_bytes())?;
    copy_into(&mut raw, 10, &kdf.t_cost.to_be_bytes())?;
    copy_into(&mut raw, 14, &kdf.p_cost.to_be_bytes())?;
    copy_into(&mut raw, 18, &kdf.chunk_size.to_be_bytes())?;
    copy_into(&mut raw, 22, &salt)?;
    copy_into(&mut raw, 38, &nonce_prefix)?;

    Ok(BackupHeader {
        kdf,
        salt,
        nonce_prefix,
        raw,
    })
}

pub(crate) fn read_header<R: Read>(reader: &mut R) -> Result<BackupHeader, AppError> {
    let mut raw = [0_u8; HEADER_BYTES];
    reader
        .read_exact(&mut raw)
        .map_err(|_| invalid_err("backup AEAD header truncated"))?;
    if raw.get(0..4) != Some(&BACKUP_AEAD_MAGIC[..]) {
        return Err(invalid_err("invalid backup AEAD magic header"));
    }
    if read_be_u16(&raw, 4)? != BACKUP_AEAD_VERSION {
        return Err(invalid_err("unsupported backup AEAD format version"));
    }
    let kdf = BackupKdfParams {
        m_cost_kib: read_be_u32(&raw, 6)?,
        t_cost: read_be_u32(&raw, 10)?,
        p_cost: read_be_u32(&raw, 14)?,
        chunk_size: read_be_u32(&raw, 18)?,
    };
    kdf.validate()?;
    let mut salt = [0_u8; SALT_BYTES];
    let mut nonce_prefix = [0_u8; NONCE_PREFIX_BYTES];
    if let Some(s) = raw.get(22..38) {
        salt.copy_from_slice(s);
    }
    if let Some(n) = raw.get(38..46) {
        nonce_prefix.copy_from_slice(n);
    }
    Ok(BackupHeader {
        kdf,
        salt,
        nonce_prefix,
        raw,
    })
}

pub(crate) fn derive_aead_key(
    passphrase: &Redacted<String>,
    header: &BackupHeader,
) -> Result<LessSafeKey, AppError> {
    let params = Params::new(
        header.kdf.m_cost_kib,
        header.kdf.t_cost,
        header.kdf.p_cost,
        Some(32),
    )
    .map_err(|_| invalid_err("invalid Argon2id KDF parameters"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut master_key = [0_u8; 32];
    argon2
        .hash_password_into(
            passphrase.expose().as_bytes(),
            &header.salt,
            &mut master_key,
        )
        .map_err(|_| invalid_err("Argon2id key derivation failed"))?;

    let hk = Hkdf::<Sha256>::new(Some(&header.salt), &master_key);
    let mut aead_raw = [0_u8; 32];
    let expand_res = hk.expand(HKDF_INFO, &mut aead_raw);
    master_key.zeroize();
    expand_res.map_err(|_| invalid_err("HKDF key expansion failed"))?;

    let unbound = UnboundKey::new(&CHACHA20_POLY1305, &aead_raw);
    aead_raw.zeroize();
    let unbound = unbound.map_err(|_| invalid_err("AEAD key initialization failed"))?;
    Ok(LessSafeKey::new(unbound))
}

pub(crate) fn build_chunk_nonce(
    prefix: [u8; NONCE_PREFIX_BYTES],
    chunk_idx: u32,
) -> Result<Nonce, AppError> {
    let mut raw = [0_u8; 12];
    let (head, tail) = raw.split_at_mut(NONCE_PREFIX_BYTES);
    head.copy_from_slice(&prefix);
    tail.copy_from_slice(&chunk_idx.to_be_bytes());
    Nonce::try_assume_unique_for_key(&raw).map_err(|_| invalid_err("invalid AEAD nonce"))
}

pub(crate) fn build_chunk_aad(
    header_raw: &[u8; HEADER_BYTES],
    chunk_idx: u32,
    is_final: bool,
) -> [u8; 55] {
    let mut aad = [0_u8; HEADER_BYTES + 8 + 1];
    let (head, rest) = aad.split_at_mut(HEADER_BYTES);
    head.copy_from_slice(header_raw);
    let (idx_slot, final_slot) = rest.split_at_mut(8);
    idx_slot.copy_from_slice(&u64::from(chunk_idx).to_be_bytes());
    if let Some(flag) = final_slot.first_mut() {
        *flag = u8::from(is_final);
    }
    aad
}

pub(crate) fn validate_passphrase(passphrase: &Redacted<String>) -> Result<(), AppError> {
    if passphrase.expose().is_empty() {
        return Err(invalid_err("backup passphrase must not be empty"));
    }
    Ok(())
}

pub(crate) fn sibling_temp_path(output_path: &Path) -> PathBuf {
    let mut os = output_path.as_os_str().to_os_string();
    os.push(format!(".tmp.{}", uuid::Uuid::now_v7()));
    PathBuf::from(os)
}

pub(crate) fn finalize_atomic_output<T>(
    temp_path: &Path,
    output_path: &Path,
    result: Result<T, AppError>,
) -> Result<T, AppError> {
    match result {
        Ok(val) => {
            if let Err(err) = fs::rename(temp_path, output_path) {
                let _ = fs::remove_file(temp_path);
                return Err(storage_err(err));
            }
            Ok(val)
        }
        Err(err) => {
            let _ = fs::remove_file(temp_path);
            Err(err)
        }
    }
}

pub(crate) fn invalid_err(msg: &str) -> AppError {
    AppError::InvalidInput {
        message: msg.to_owned(),
    }
}

pub(crate) fn storage_err(err: std::io::Error) -> AppError {
    AppError::Storage(Box::new(err))
}

fn copy_into(dst: &mut [u8], offset: usize, src: &[u8]) -> Result<(), AppError> {
    let end = offset
        .checked_add(src.len())
        .ok_or_else(|| invalid_err("buffer offset overflow"))?;
    let slot = dst
        .get_mut(offset..end)
        .ok_or_else(|| invalid_err("buffer slice out of bounds"))?;
    slot.copy_from_slice(src);
    Ok(())
}

fn read_be_u16(src: &[u8], offset: usize) -> Result<u16, AppError> {
    let bytes = src
        .get(offset..offset + 2)
        .and_then(|s| <[u8; 2]>::try_from(s).ok())
        .ok_or_else(|| invalid_err("header slice out of bounds"))?;
    Ok(u16::from_be_bytes(bytes))
}

fn read_be_u32(src: &[u8], offset: usize) -> Result<u32, AppError> {
    let bytes = src
        .get(offset..offset + 4)
        .and_then(|s| <[u8; 4]>::try_from(s).ok())
        .ok_or_else(|| invalid_err("header slice out of bounds"))?;
    Ok(u32::from_be_bytes(bytes))
}

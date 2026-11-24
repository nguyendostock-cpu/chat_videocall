//! Chunked `64 KiB` AEAD Encrypted Local Backup (`Argon2id` + `HKDF-SHA256` +
//! `ring::aead::CHACHA20_POLY1305` + `SHA-256` integrity trailer) (`US-032` AC#2, `ADR-010`).

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use ring::aead::{Aad, LessSafeKey};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};

use crate::secrets::SecretString;
use crate::storage::DbConnectionFactory;

use super::archive::{
    BackupPayload, ExportedTombstone, ImportReport, extract_snapshot, merge_snapshot_into_db,
};
use super::local_backup_codec::{
    AEAD_TAG_BYTES, BACKUP_HEADER_BYTES, ParsedHeader, SHA256_BYTES, build_chunk_aad, chunk_nonce,
    derive_backup_aead_key, encode_header, parse_header,
};
use super::{BACKUP_CHUNK_SIZE_BYTES, BackupTransferError};

pub use super::local_backup_codec::BackupKdfParams;

/// Summary returned after exporting an encrypted local backup archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupExportSummary {
    pub total_chunks: u32,
    pub plaintext_bytes: u64,
    pub encrypted_file_bytes: u64,
    pub archive_sha256_hex: String,
    pub conversations_exported: usize,
    pub messages_exported: usize,
}

/// Exports the local `SQLite` database into a `64 KiB`-chunked AEAD backup file protected by
/// `Argon2id` + `ChaCha20-Poly1305` and authenticated end-to-end by a `SHA-256` trailer.
pub fn export_encrypted_backup(
    db_factory: &DbConnectionFactory,
    output_path: &Path,
    passphrase: &SecretString,
    kdf_params: BackupKdfParams,
    now_ms: i64,
) -> Result<BackupExportSummary, BackupTransferError> {
    if passphrase.is_empty() {
        return Err(BackupTransferError::InvalidInput(
            "backup passphrase must not be empty".to_owned(),
        ));
    }

    let reader = db_factory.open_reader()?;
    let payload = extract_snapshot(&reader, now_ms)?;
    drop(reader);

    let plaintext = serde_json::to_vec(&payload)
        .map_err(|err| BackupTransferError::Serialization(err.to_string()))?;
    let total_chunks = u32::try_from(plaintext.len().div_ceil(BACKUP_CHUNK_SIZE_BYTES).max(1))
        .map_err(|_| BackupTransferError::InvalidInput("backup exceeds max chunks".to_owned()))?;

    let rng = SystemRandom::new();
    let mut salt = [0_u8; 16];
    let mut backup_id = [0_u8; 16];
    rng.fill(&mut salt)
        .map_err(|_| BackupTransferError::AuthenticationFailed("CSPRNG salt error".to_owned()))?;
    rng.fill(&mut backup_id)
        .map_err(|_| BackupTransferError::AuthenticationFailed("CSPRNG id error".to_owned()))?;

    let aead_key = derive_backup_aead_key(passphrase, &salt, &backup_id, kdf_params)?;
    let header = encode_header(
        kdf_params,
        &salt,
        &backup_id,
        total_chunks,
        u64::try_from(plaintext.len()).unwrap_or(0),
    );

    let tmp_path = output_path.with_extension("bak.tmp");
    let (encrypted_file_bytes, archive_sha256_hex) = write_encrypted_chunks(
        &tmp_path,
        &header,
        &plaintext,
        &backup_id,
        total_chunks,
        &aead_key,
    )?;
    fs::rename(&tmp_path, output_path)?;

    Ok(BackupExportSummary {
        total_chunks,
        plaintext_bytes: u64::try_from(plaintext.len()).unwrap_or(0),
        encrypted_file_bytes,
        archive_sha256_hex,
        conversations_exported: payload.conversations.len(),
        messages_exported: payload.messages.len(),
    })
}

/// Verifies `SHA-256` integrity, decrypts all `64 KiB` AEAD chunks with `passphrase`, and
/// atomically merges conversations/messages/tombstones into `db_factory` with `FTS5` rebuild.
pub fn import_encrypted_backup(
    db_factory: &DbConnectionFactory,
    backup_path: &Path,
    passphrase: &SecretString,
    extra_tombstones: &[ExportedTombstone],
) -> Result<ImportReport, BackupTransferError> {
    if passphrase.is_empty() {
        return Err(BackupTransferError::InvalidInput(
            "backup passphrase must not be empty".to_owned(),
        ));
    }

    let raw = fs::read(backup_path)?;
    if raw.len() < BACKUP_HEADER_BYTES + SHA256_BYTES {
        return Err(BackupTransferError::IntegrityCheckFailed(
            "backup file is truncated".to_owned(),
        ));
    }

    let split_idx = raw.len() - SHA256_BYTES;
    let (body, trailer_sha) = raw.split_at(split_idx);
    if Sha256::digest(body).as_slice() != trailer_sha {
        return Err(BackupTransferError::IntegrityCheckFailed(
            "backup archive SHA-256 checksum mismatch".to_owned(),
        ));
    }

    let (header_bytes, chunks_bytes) = body.split_at(BACKUP_HEADER_BYTES);
    let header = parse_header(header_bytes)?;
    let aead_key = derive_backup_aead_key(passphrase, &header.salt, &header.backup_id, header.kdf)?;
    let plaintext = decrypt_all_chunks(chunks_bytes, &header, &aead_key)?;

    let payload: BackupPayload = serde_json::from_slice(&plaintext)
        .map_err(|err| BackupTransferError::Serialization(err.to_string()))?;

    let mut writer = db_factory.open_writer()?;
    merge_snapshot_into_db(&mut writer, &payload, extra_tombstones)
}

fn write_encrypted_chunks(
    tmp_path: &Path,
    header: &[u8; BACKUP_HEADER_BYTES],
    plaintext: &[u8],
    backup_id: &[u8; 16],
    total_chunks: u32,
    aead_key: &LessSafeKey,
) -> Result<(u64, String), BackupTransferError> {
    let mut file = File::create(tmp_path)?;
    let mut hasher = Sha256::new();

    file.write_all(header)?;
    hasher.update(header);

    for chunk_idx in 0..total_chunks {
        let start = usize::try_from(chunk_idx).unwrap_or(0) * BACKUP_CHUNK_SIZE_BYTES;
        let end = (start + BACKUP_CHUNK_SIZE_BYTES).min(plaintext.len());
        let slice = plaintext.get(start..end).unwrap_or(&[]);

        let mut in_out = slice.to_vec();
        let aad = build_chunk_aad(backup_id, chunk_idx, total_chunks);
        aead_key
            .seal_in_place_append_tag(chunk_nonce(chunk_idx), Aad::from(&aad), &mut in_out)
            .map_err(|_| {
                BackupTransferError::AuthenticationFailed(
                    "backup chunk AEAD seal failed".to_owned(),
                )
            })?;

        let ct_len = u32::try_from(in_out.len())
            .map_err(|_| BackupTransferError::InvalidInput("chunk too large".to_owned()))?;
        let len_bytes = ct_len.to_le_bytes();
        file.write_all(&len_bytes)?;
        file.write_all(&in_out)?;
        hasher.update(len_bytes);
        hasher.update(&in_out);
    }

    let digest = hasher.finalize();
    file.write_all(&digest)?;
    file.sync_all()?;
    let total_bytes = file.metadata()?.len();
    Ok((total_bytes, hex::encode(digest)))
}

fn decrypt_all_chunks(
    mut cursor: &[u8],
    header: &ParsedHeader,
    aead_key: &LessSafeKey,
) -> Result<Vec<u8>, BackupTransferError> {
    let cap = usize::try_from(header.plaintext_len).unwrap_or(0);
    let mut plaintext = Vec::with_capacity(cap);

    for chunk_idx in 0..header.total_chunks {
        let mut len_buf = [0_u8; 4];
        cursor.read_exact(&mut len_buf).map_err(|_| {
            BackupTransferError::IntegrityCheckFailed(
                "unexpected EOF reading chunk length".to_owned(),
            )
        })?;
        let ct_len = usize::try_from(u32::from_le_bytes(len_buf)).unwrap_or(0);
        if ct_len < AEAD_TAG_BYTES || ct_len > header.chunk_size + AEAD_TAG_BYTES {
            return Err(BackupTransferError::IntegrityCheckFailed(
                "backup chunk length out of bounds".to_owned(),
            ));
        }

        let Some((ct_slice, rest)) = cursor.split_at_checked(ct_len) else {
            return Err(BackupTransferError::IntegrityCheckFailed(
                "unexpected EOF reading encrypted chunk".to_owned(),
            ));
        };
        cursor = rest;

        let mut buf = ct_slice.to_vec();
        let aad = build_chunk_aad(&header.backup_id, chunk_idx, header.total_chunks);
        let plain = aead_key
            .open_in_place(chunk_nonce(chunk_idx), Aad::from(&aad), &mut buf)
            .map_err(|_| {
                BackupTransferError::AuthenticationFailed(
                    "wrong backup passphrase or tampered chunk".to_owned(),
                )
            })?;
        plaintext.extend_from_slice(plain);
    }

    if !cursor.is_empty() || u64::try_from(plaintext.len()).ok() != Some(header.plaintext_len) {
        return Err(BackupTransferError::IntegrityCheckFailed(
            "decrypted backup length mismatch".to_owned(),
        ));
    }
    Ok(plaintext)
}

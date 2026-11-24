//! Pure-Rust streaming AEAD (`Argon2id` + `HKDF-SHA256` + `ring::aead::CHACHA20_POLY1305`)
//! backup encryption/decryption (`SEC-G2-L03`, `ADR-010`, `0` OpenSSL).

use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, Read, Write};
use std::path::Path;

use ring::aead::{Aad, LessSafeKey};

use crate::backup_aead_format::{
    AEAD_TAG_BYTES, BackupHeader, HEADER_BYTES, build_chunk_aad, build_chunk_nonce,
    derive_aead_key, finalize_atomic_output, generate_header, invalid_err, read_header,
    sibling_temp_path, storage_err, validate_passphrase,
};
use crate::error::AppError;
use crate::security::Redacted;

pub use crate::backup_aead_format::{
    BACKUP_AEAD_MAGIC, BACKUP_AEAD_VERSION, BACKUP_DEFAULT_CHUNK_BYTES, BACKUP_MAX_CHUNK_BYTES,
    BACKUP_MIN_CHUNK_BYTES, BackupKdfParams,
};

/// Byte and chunk accounting returned by `seal_*` and `open_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupSealSummary {
    pub plaintext_bytes: u64,
    pub sealed_bytes: u64,
    pub chunk_count: u64,
}

/// Seals a plaintext byte slice into an authenticated AEAD backup envelope.
pub fn seal_bytes(
    plaintext: &[u8],
    passphrase: &Redacted<String>,
    kdf: BackupKdfParams,
) -> Result<Vec<u8>, AppError> {
    let mut reader = Cursor::new(plaintext);
    let mut out = Vec::with_capacity(plaintext.len().saturating_add(HEADER_BYTES + 64));
    let _ = seal_reader_to_writer(&mut reader, &mut out, passphrase, kdf)?;
    Ok(out)
}

/// Opens and authenticates an AEAD-sealed backup byte slice.
pub fn open_bytes(sealed: &[u8], passphrase: &Redacted<String>) -> Result<Vec<u8>, AppError> {
    let mut reader = Cursor::new(sealed);
    let mut out = Vec::new();
    let _ = open_reader_to_writer(&mut reader, &mut out, passphrase)?;
    Ok(out)
}

/// Seals a plaintext file on disk into an AEAD-encrypted backup file (atomic temp + rename).
pub fn seal_file(
    input_path: &Path,
    output_path: &Path,
    passphrase: &Redacted<String>,
    kdf: BackupKdfParams,
) -> Result<BackupSealSummary, AppError> {
    let in_file = File::open(input_path).map_err(storage_err)?;
    let temp_path = sibling_temp_path(output_path);
    let res = (|| -> Result<BackupSealSummary, AppError> {
        let out_file = File::create(&temp_path).map_err(storage_err)?;
        let mut reader = BufReader::new(in_file);
        let mut writer = BufWriter::new(out_file);
        let summary = seal_reader_to_writer(&mut reader, &mut writer, passphrase, kdf)?;
        writer.flush().map_err(storage_err)?;
        let inner = writer
            .into_inner()
            .map_err(|e| storage_err(e.into_error()))?;
        inner.sync_all().map_err(storage_err)?;
        Ok(summary)
    })();
    finalize_atomic_output(&temp_path, output_path, res)
}

/// Opens and authenticates an AEAD backup file on disk (atomic temp + rename; deletes temp on tamper).
pub fn open_file(
    input_path: &Path,
    output_path: &Path,
    passphrase: &Redacted<String>,
) -> Result<BackupSealSummary, AppError> {
    let in_file = File::open(input_path).map_err(storage_err)?;
    let temp_path = sibling_temp_path(output_path);
    let res = (|| -> Result<BackupSealSummary, AppError> {
        let out_file = File::create(&temp_path).map_err(storage_err)?;
        let mut reader = BufReader::new(in_file);
        let mut writer = BufWriter::new(out_file);
        let summary = open_reader_to_writer(&mut reader, &mut writer, passphrase)?;
        writer.flush().map_err(storage_err)?;
        let inner = writer
            .into_inner()
            .map_err(|e| storage_err(e.into_error()))?;
        inner.sync_all().map_err(storage_err)?;
        Ok(summary)
    })();
    finalize_atomic_output(&temp_path, output_path, res)
}

/// Streams plaintext from `reader` into AEAD-sealed chunks on `writer`.
pub fn seal_reader_to_writer<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    passphrase: &Redacted<String>,
    kdf: BackupKdfParams,
) -> Result<BackupSealSummary, AppError> {
    validate_passphrase(passphrase)?;
    kdf.validate()?;
    let header = generate_header(kdf)?;
    let aead_key = derive_aead_key(passphrase, &header)?;
    writer.write_all(&header.raw).map_err(storage_err)?;

    let chunk_cap = usize::try_from(kdf.chunk_size).map_err(|_| invalid_err("chunk overflow"))?;
    let mut current = vec![0_u8; chunk_cap];
    let mut next_buf = vec![0_u8; chunk_cap];
    let mut cur_len = read_up_to(reader, &mut current)?;
    let mut chunk_idx = 0_u32;
    let mut plaintext_bytes = 0_u64;
    let mut sealed_bytes = HEADER_BYTES as u64;

    loop {
        let next_len = if cur_len == chunk_cap {
            read_up_to(reader, &mut next_buf)?
        } else {
            0
        };
        let is_final = next_len == 0;
        let slice = current.get(..cur_len).unwrap_or(&[]);
        let written = write_sealed_chunk(writer, &aead_key, &header, chunk_idx, is_final, slice)?;
        plaintext_bytes = plaintext_bytes.saturating_add(cur_len as u64);
        sealed_bytes = sealed_bytes.saturating_add(written);
        if is_final {
            return Ok(BackupSealSummary {
                plaintext_bytes,
                sealed_bytes,
                chunk_count: u64::from(chunk_idx).saturating_add(1),
            });
        }
        chunk_idx = chunk_idx
            .checked_add(1)
            .ok_or_else(|| invalid_err("backup exceeds maximum chunk index"))?;
        std::mem::swap(&mut current, &mut next_buf);
        cur_len = next_len;
    }
}

/// Authenticates and decrypts an AEAD backup stream from `reader` into `writer`.
pub fn open_reader_to_writer<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    passphrase: &Redacted<String>,
) -> Result<BackupSealSummary, AppError> {
    validate_passphrase(passphrase)?;
    let header = read_header(reader)?;
    let aead_key = derive_aead_key(passphrase, &header)?;

    let max_ct_len = usize::try_from(header.kdf.chunk_size)
        .map_err(|_| invalid_err("chunk overflow"))?
        .saturating_add(AEAD_TAG_BYTES);
    let mut chunk_idx = 0_u32;
    let mut plaintext_bytes = 0_u64;
    let mut sealed_bytes = HEADER_BYTES as u64;

    let Some(mut cur_ct) = read_framed_chunk(reader, max_ct_len)? else {
        return Err(invalid_err("backup AEAD truncated: missing chunks"));
    };

    loop {
        let next_ct = read_framed_chunk(reader, max_ct_len)?;
        let is_final = next_ct.is_none();
        let frame_bytes = (4_u64).saturating_add(cur_ct.len() as u64);
        let nonce = build_chunk_nonce(header.nonce_prefix, chunk_idx)?;
        let aad = build_chunk_aad(&header.raw, chunk_idx, is_final);
        let plain = aead_key
            .open_in_place(nonce, Aad::from(&aad), &mut cur_ct)
            .map_err(|_| invalid_err("backup AEAD authentication failed"))?;
        writer.write_all(plain).map_err(storage_err)?;
        plaintext_bytes = plaintext_bytes.saturating_add(plain.len() as u64);
        sealed_bytes = sealed_bytes.saturating_add(frame_bytes);

        match next_ct {
            None => {
                return Ok(BackupSealSummary {
                    plaintext_bytes,
                    sealed_bytes,
                    chunk_count: u64::from(chunk_idx).saturating_add(1),
                });
            }
            Some(buf) => {
                chunk_idx = chunk_idx
                    .checked_add(1)
                    .ok_or_else(|| invalid_err("backup exceeds maximum chunk index"))?;
                cur_ct = buf;
            }
        }
    }
}

fn write_sealed_chunk<W: Write>(
    writer: &mut W,
    key: &LessSafeKey,
    header: &BackupHeader,
    chunk_idx: u32,
    is_final: bool,
    plaintext: &[u8],
) -> Result<u64, AppError> {
    let mut buf = Vec::with_capacity(plaintext.len().saturating_add(AEAD_TAG_BYTES));
    buf.extend_from_slice(plaintext);
    let nonce = build_chunk_nonce(header.nonce_prefix, chunk_idx)?;
    let aad = build_chunk_aad(&header.raw, chunk_idx, is_final);
    key.seal_in_place_append_tag(nonce, Aad::from(&aad), &mut buf)
        .map_err(|_| invalid_err("backup AEAD encryption failed"))?;

    let ct_len = u32::try_from(buf.len()).map_err(|_| invalid_err("chunk ciphertext overflow"))?;
    writer
        .write_all(&ct_len.to_be_bytes())
        .map_err(storage_err)?;
    writer.write_all(&buf).map_err(storage_err)?;
    Ok((4_u64).saturating_add(buf.len() as u64))
}

fn read_framed_chunk<R: Read>(
    reader: &mut R,
    max_ct_len: usize,
) -> Result<Option<Vec<u8>>, AppError> {
    let mut len_buf = [0_u8; 4];
    let read_n = read_up_to(reader, &mut len_buf)?;
    if read_n == 0 {
        return Ok(None);
    }
    if read_n < 4 {
        return Err(invalid_err("backup AEAD truncated inside chunk length"));
    }
    let ct_len = usize::try_from(u32::from_be_bytes(len_buf))
        .map_err(|_| invalid_err("backup chunk length overflow"))?;
    if ct_len < AEAD_TAG_BYTES || ct_len > max_ct_len {
        return Err(invalid_err("backup AEAD chunk length out of bounds"));
    }
    let mut buf = vec![0_u8; ct_len];
    reader
        .read_exact(&mut buf)
        .map_err(|_| invalid_err("backup AEAD truncated inside chunk payload"))?;
    Ok(Some(buf))
}

fn read_up_to<R: Read>(reader: &mut R, dst: &mut [u8]) -> Result<usize, AppError> {
    let mut filled = 0;
    while filled < dst.len() {
        let Some(slice) = dst.get_mut(filled..) else {
            break;
        };
        let n = reader.read(slice).map_err(storage_err)?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

#[cfg(test)]
#[path = "backup_aead_tests.rs"]
mod tests;

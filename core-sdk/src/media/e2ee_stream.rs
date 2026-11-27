//! `CME1` chunked streaming AEAD (`ChaCha20-Poly1305` via `ring::aead`) for E2EE media files
//! (`media-attachment-review.md` §2.4.3, Wave 5.3 `M3`, `0` `unsafe`, `<= 64 KiB` RAM chunks).

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom as _, SystemRandom};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroize as _;

use crate::transport::{CoreErrorCode, TransportError};

pub const CME1_MAGIC: &[u8; 4] = b"CME1";
pub const CME1_CHUNK_PLAIN_CAP: u32 = 65_536;
pub const CME1_CHUNK_PLAIN_CAP_USIZE: usize = 65_536;
pub const CME1_HEADER_LEN: usize = 16;
pub const CME1_KEY_LEN: usize = 32;
pub const CME1_NONCE_PREFIX_LEN: usize = 8;
pub const CME1_TAG_LEN: usize = 16;
pub const CME1_CHUNK_FRAMING_LEN: usize = 5;
pub const AEAD_MAX_OVERHEAD_BYTES: u64 = 16_384;
pub const AEAD_THUMB_MAX_OVERHEAD_BYTES: u64 = 1_024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedStreamResult {
    pub plaintext_bytes: u64,
    pub ciphertext_bytes: u64,
    pub plaintext_sha256: String,
    pub ciphertext_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecryptedStreamResult {
    pub plaintext_bytes: u64,
    pub plaintext_sha256: String,
}

struct Cme1Cipher {
    cipher: LessSafeKey,
    prefix: [u8; CME1_NONCE_PREFIX_LEN],
}

impl Cme1Cipher {
    fn new(key: &[u8; CME1_KEY_LEN], prefix: [u8; 8]) -> Result<Self, TransportError> {
        let u = UnboundKey::new(&CHACHA20_POLY1305, key).map_err(|_| inv("aead key init"))?;
        Ok(Self {
            cipher: LessSafeKey::new(u),
            prefix,
        })
    }

    fn nonce_and_aad(&self, idx: u32, is_final: u8) -> (Nonce, [u8; 17]) {
        let be = idx.to_be_bytes();
        let (mut n, mut a) = ([0_u8; 12], [0_u8; 17]);
        n[0..8].copy_from_slice(&self.prefix);
        n[8..12].copy_from_slice(&be);
        a[0..4].copy_from_slice(CME1_MAGIC);
        a[4..12].copy_from_slice(&self.prefix);
        a[12..16].copy_from_slice(&be);
        a[16] = is_final;
        (Nonce::assume_unique_for_key(n), a)
    }

    fn seal_chunk(
        &self,
        (idx, is_final): (u32, u8),
        plain: &[u8],
        work: &mut Vec<u8>,
        w: &mut impl Write,
        hash: &mut Sha256,
    ) -> Result<u64, TransportError> {
        work.clear();
        work.extend_from_slice(plain);
        let (nonce, aad) = self.nonce_and_aad(idx, is_final);
        if self
            .cipher
            .seal_in_place_append_tag(nonce, Aad::from(&aad), work)
            .is_err()
        {
            work.zeroize();
            return Err(err(CoreErrorCode::Internal, "cme1 seal failed"));
        }
        let len = u32::try_from(plain.len()).map_err(|_| err(CoreErrorCode::Internal, "len"))?;
        let mut frame = [0_u8; CME1_CHUNK_FRAMING_LEN];
        frame[0] = is_final;
        frame[1..5].copy_from_slice(&len.to_be_bytes());
        write_hash(w, hash, &frame, CoreErrorCode::Internal)?;
        write_hash(w, hash, work, CoreErrorCode::Internal)?;
        let n = u64::try_from(CME1_CHUNK_FRAMING_LEN + work.len()).unwrap_or(0);
        work.zeroize();
        Ok(n)
    }

    fn open_chunk(
        &self,
        (idx, is_final, len): (u32, u8, usize),
        r: &mut impl Read,
        work: &mut Vec<u8>,
        w: &mut impl Write,
        hash: &mut Sha256,
    ) -> Result<(), TransportError> {
        work.resize(len.saturating_add(CME1_TAG_LEN), 0);
        if r.read_exact(work).is_err() {
            work.zeroize();
            return Err(inv("truncated chunk body"));
        }
        let (nonce, aad) = self.nonce_and_aad(idx, is_final);
        let Ok(plain) = self.cipher.open_in_place(nonce, Aad::from(&aad), work) else {
            work.zeroize();
            return Err(inv("cme1 aead auth failed"));
        };
        let write_ok =
            plain.len() == len && write_hash(w, hash, plain, CoreErrorCode::InvalidInput).is_ok();
        work.zeroize();
        if !write_ok {
            return Err(inv("write plaintext failed"));
        }
        Ok(())
    }
}

pub fn generate_e2ee_media_key_and_nonce() -> Result<([u8; 32], [u8; 8]), TransportError> {
    let rng = SystemRandom::new();
    let (mut key, mut nonce) = ([0_u8; 32], [0_u8; 8]);
    rng.fill(&mut key)
        .map_err(|_| err(CoreErrorCode::Internal, "csprng key"))?;
    rng.fill(&mut nonce)
        .map_err(|_| err(CoreErrorCode::Internal, "csprng nonce"))?;
    Ok((key, nonce))
}

pub fn encrypt_file_streaming(
    src: &Path,
    dst: &Path,
    key: &[u8; 32],
    nonce: &[u8; 8],
    max_bytes: u64,
) -> Result<EncryptedStreamResult, TransportError> {
    let res = run_encrypt(src, dst, key, *nonce, max_bytes);
    if res.is_err() {
        let _ = fs::remove_file(dst);
    }
    res
}

pub async fn encrypt_file_streaming_async(
    src: PathBuf,
    dst: PathBuf,
    mut key: [u8; 32],
    nonce: [u8; 8],
    max_bytes: u64,
) -> Result<EncryptedStreamResult, TransportError> {
    tokio::task::spawn_blocking(move || {
        let res = encrypt_file_streaming(&src, &dst, &key, &nonce, max_bytes);
        key.zeroize();
        res
    })
    .await
    .map_err(|e| err(CoreErrorCode::Internal, &format!("encrypt task: {e}")))?
}

pub fn decrypt_file_streaming(
    src: &Path,
    dst: &Path,
    key: &[u8; 32],
    nonce: &[u8; 8],
    expected_sha: Option<&str>,
    max_bytes: u64,
) -> Result<DecryptedStreamResult, TransportError> {
    let res = run_decrypt(src, dst, key, *nonce, expected_sha, max_bytes);
    if res.is_err() {
        let _ = fs::remove_file(dst);
    }
    res
}

pub async fn decrypt_file_streaming_async(
    src: PathBuf,
    dst: PathBuf,
    mut key: [u8; 32],
    nonce: [u8; 8],
    expected_sha: Option<String>,
    max_bytes: u64,
) -> Result<DecryptedStreamResult, TransportError> {
    tokio::task::spawn_blocking(move || {
        let res =
            decrypt_file_streaming(&src, &dst, &key, &nonce, expected_sha.as_deref(), max_bytes);
        key.zeroize();
        res
    })
    .await
    .map_err(|e| err(CoreErrorCode::Internal, &format!("decrypt task: {e}")))?
}

fn run_encrypt(
    src: &Path,
    dst: &Path,
    key: &[u8; 32],
    prefix: [u8; 8],
    max_bytes: u64,
) -> Result<EncryptedStreamResult, TransportError> {
    let len = fs::metadata(src).map_err(|_| inv("stat plaintext"))?.len();
    if len == 0 {
        return Err(inv("cannot encrypt empty file"));
    }
    if len > max_bytes {
        return Err(err(
            CoreErrorCode::PayloadTooLarge,
            "plaintext exceeds size limit",
        ));
    }
    let ctx = Cme1Cipher::new(key, prefix)?;
    let mut r = BufReader::new(File::open(src).map_err(|_| inv("open plaintext"))?);
    let mut w =
        BufWriter::new(File::create(dst).map_err(|_| err(CoreErrorCode::Internal, "create"))?);
    let (mut p_hash, mut c_hash) = (Sha256::new(), Sha256::new());
    let mut hdr = [0_u8; CME1_HEADER_LEN];
    hdr[0..4].copy_from_slice(CME1_MAGIC);
    hdr[4..8].copy_from_slice(&CME1_CHUNK_PLAIN_CAP.to_be_bytes());
    hdr[8..16].copy_from_slice(&prefix);
    write_hash(&mut w, &mut c_hash, &hdr, CoreErrorCode::Internal)?;
    let (p_bytes, c_bytes) =
        encrypt_chunks(&ctx, &mut r, &mut w, &mut p_hash, &mut c_hash, max_bytes)?;
    w.flush()
        .map_err(|_| err(CoreErrorCode::Internal, "flush"))?;
    Ok(EncryptedStreamResult {
        plaintext_bytes: p_bytes,
        ciphertext_bytes: c_bytes,
        plaintext_sha256: hex::encode(p_hash.finalize()),
        ciphertext_sha256: hex::encode(c_hash.finalize()),
    })
}

fn encrypt_chunks(
    ctx: &Cme1Cipher,
    r: &mut impl Read,
    w: &mut impl Write,
    p_hash: &mut Sha256,
    c_hash: &mut Sha256,
    max_bytes: u64,
) -> Result<(u64, u64), TransportError> {
    let (mut p_bytes, mut c_bytes, mut idx) = (0_u64, 16_u64, 0_u32);
    let mut buf = vec![0_u8; CME1_CHUNK_PLAIN_CAP_USIZE + 1];
    let mut work = Vec::with_capacity(CME1_CHUNK_PLAIN_CAP_USIZE + CME1_TAG_LEN);
    let mut filled = read_fill(r, &mut buf)?;
    if filled == 0 {
        return Err(inv("cannot encrypt empty file"));
    }
    loop {
        let (len, more) = (
            filled.min(CME1_CHUNK_PLAIN_CAP_USIZE),
            filled > CME1_CHUNK_PLAIN_CAP_USIZE,
        );
        p_bytes = p_bytes.saturating_add(u64::try_from(len).unwrap_or(0));
        if p_bytes > max_bytes {
            buf.zeroize();
            return Err(err(
                CoreErrorCode::PayloadTooLarge,
                "plaintext exceeds size limit",
            ));
        }
        let slice = buf.get(..len).unwrap_or_default();
        p_hash.update(slice);
        c_bytes = c_bytes.saturating_add(ctx.seal_chunk(
            (idx, u8::from(!more)),
            slice,
            &mut work,
            w,
            c_hash,
        )?);
        if !more {
            break;
        }
        let carry = buf.get(CME1_CHUNK_PLAIN_CAP_USIZE).copied();
        if let (Some(c), Some(first)) = (carry, buf.first_mut()) {
            *first = c;
        }
        filled = 1_usize.saturating_add(read_fill(r, buf.get_mut(1..).unwrap_or_default())?);
        idx = idx
            .checked_add(1)
            .ok_or_else(|| err(CoreErrorCode::PayloadTooLarge, "chunk overflow"))?;
    }
    buf.zeroize();
    Ok((p_bytes, c_bytes))
}

fn run_decrypt(
    src: &Path,
    dst: &Path,
    key: &[u8; 32],
    prefix: [u8; 8],
    expected_sha: Option<&str>,
    max_bytes: u64,
) -> Result<DecryptedStreamResult, TransportError> {
    let ctx = Cme1Cipher::new(key, prefix)?;
    let mut r = BufReader::new(File::open(src).map_err(|_| inv("open ciphertext"))?);
    let mut hdr = [0_u8; CME1_HEADER_LEN];
    r.read_exact(&mut hdr)
        .map_err(|_| inv("truncated header"))?;
    let cap = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    if &hdr[0..4] != CME1_MAGIC || cap != CME1_CHUNK_PLAIN_CAP || &hdr[8..16] != prefix.as_slice() {
        return Err(inv("invalid cme1 header"));
    }
    let mut w = BufWriter::new(File::create(dst).map_err(|_| inv("create plaintext"))?);
    let (mut hash, mut p_bytes, mut idx) = (Sha256::new(), 0_u64, 0_u32);
    let mut work = Vec::with_capacity(CME1_CHUNK_PLAIN_CAP_USIZE + CME1_TAG_LEN);
    loop {
        let (is_final, len) = read_chunk_frame(&mut r)?;
        p_bytes = p_bytes
            .checked_add(u64::try_from(len).unwrap_or(u64::MAX))
            .filter(|&n| n <= max_bytes)
            .ok_or_else(|| inv("plaintext bound"))?;
        ctx.open_chunk((idx, is_final, len), &mut r, &mut work, &mut w, &mut hash)?;
        if is_final == 0x01 {
            let mut extra = [0_u8; 1];
            if r.read(&mut extra).map_err(|_| inv("eof check"))? != 0 {
                return Err(inv("trailing bytes after final chunk"));
            }
            break;
        }
        idx = idx.checked_add(1).ok_or_else(|| inv("chunk overflow"))?;
    }
    w.flush().map_err(|_| inv("flush failed"))?;
    drop(w);
    let sha = hex::encode(hash.finalize());
    if let Some(exp) = expected_sha.map(str::trim).filter(|s| !s.is_empty())
        && !sha.eq_ignore_ascii_case(exp)
    {
        return Err(inv("decrypted plaintext sha256 mismatch"));
    }
    Ok(DecryptedStreamResult {
        plaintext_bytes: p_bytes,
        plaintext_sha256: sha,
    })
}

fn read_chunk_frame(r: &mut impl Read) -> Result<(u8, usize), TransportError> {
    let mut f = [0_u8; CME1_CHUNK_FRAMING_LEN];
    r.read_exact(&mut f)
        .map_err(|_| inv("truncated chunk header"))?;
    let len = usize::try_from(u32::from_be_bytes([f[1], f[2], f[3], f[4]]))
        .map_err(|_| inv("plain_len"))?;
    match f[0] {
        0x00 if len == CME1_CHUNK_PLAIN_CAP_USIZE => Ok((0x00, len)),
        0x01 if (1..=CME1_CHUNK_PLAIN_CAP_USIZE).contains(&len) => Ok((0x01, len)),
        _ => Err(inv("invalid chunk flag or len")),
    }
}

fn write_hash(
    w: &mut impl Write,
    h: &mut Sha256,
    bytes: &[u8],
    code: CoreErrorCode,
) -> Result<(), TransportError> {
    w.write_all(bytes).map_err(|_| err(code, "write failed"))?;
    h.update(bytes);
    Ok(())
}

fn read_fill(r: &mut impl Read, buf: &mut [u8]) -> Result<usize, TransportError> {
    let mut total = 0_usize;
    while total < buf.len() {
        let Some(slice) = buf.get_mut(total..) else {
            break;
        };
        let n = r
            .read(slice)
            .map_err(|_| err(CoreErrorCode::Internal, "read failed"))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n);
    }
    Ok(total)
}

fn inv(msg: &str) -> TransportError {
    TransportError::new(CoreErrorCode::InvalidInput, msg)
}

fn err(code: CoreErrorCode, msg: &str) -> TransportError {
    TransportError::new(code, msg)
}

#[cfg(test)]
#[path = "e2ee_stream_tests.rs"]
mod tests;

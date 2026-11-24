//! `HKDF-SHA256`, `ChaCha20-Poly1305` AEAD (`ring::aead`), and base64 codecs (`ADR-010`).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use hkdf::Hkdf;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use sha2::Sha256;
use zeroize::Zeroize;

use super::crypto::{Redacted, SecretKey32};
use super::error::E2eeError;

/// `ChaCha20-Poly1305` AEAD nonce length in bytes (96-bit).
pub const AEAD_NONCE_LEN: usize = 12;

/// `ChaCha20-Poly1305` Poly1305 authentication tag length in bytes (128-bit).
pub const AEAD_TAG_LEN: usize = 16;

/// Expands keying material using `HKDF-SHA256` into a fixed-size output array.
pub fn hkdf_sha256_expand<const N: usize>(
    salt: Option<&[u8]>,
    ikm: &[u8],
    info: &[u8],
) -> Result<[u8; N], E2eeError> {
    let hk = Hkdf::<Sha256>::new(salt, ikm);
    let mut okm = [0_u8; N];
    hk.expand(info, &mut okm)
        .map_err(|_| E2eeError::CryptoFailure("hkdf expand"))?;
    Ok(okm)
}

/// Derives a pair of independent 32-byte secrets via `HKDF-SHA256` (zeroizing intermediate RAM).
pub fn hkdf_sha256_pair(
    salt: &[u8],
    ikm: &[u8],
    info: &[u8],
) -> Result<(SecretKey32, SecretKey32), E2eeError> {
    let mut okm = hkdf_sha256_expand::<64>(Some(salt), ikm, info)?;
    let mut first = [0_u8; 32];
    let mut second = [0_u8; 32];
    let (left, right) = okm.split_at(32);
    first.copy_from_slice(left);
    second.copy_from_slice(right);
    okm.zeroize();
    Ok((
        SecretKey32::from_bytes(first),
        SecretKey32::from_bytes(second),
    ))
}

/// Encrypts `plaintext` with `ring::aead::CHACHA20_POLY1305` and returns `ciphertext || 16B tag`.
pub fn aead_seal(
    key: &SecretKey32,
    nonce_bytes: &[u8; AEAD_NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, E2eeError> {
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, key.as_bytes())
        .map_err(|_| E2eeError::CryptoFailure("aead key init"))?;
    let less_safe = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(*nonce_bytes);
    let mut buffer = Vec::with_capacity(plaintext.len().saturating_add(AEAD_TAG_LEN));
    buffer.extend_from_slice(plaintext);
    less_safe
        .seal_in_place_append_tag(nonce, Aad::from(aad), &mut buffer)
        .map_err(|_| E2eeError::CryptoFailure("aead seal"))?;
    Ok(buffer)
}

/// Authenticates and decrypts `ciphertext_and_tag` using `ring::aead::CHACHA20_POLY1305`.
pub fn aead_open(
    key: &SecretKey32,
    nonce_bytes: &[u8; AEAD_NONCE_LEN],
    aad: &[u8],
    ciphertext_and_tag: &[u8],
) -> Result<Redacted<Vec<u8>>, E2eeError> {
    if ciphertext_and_tag.len() < AEAD_TAG_LEN {
        return Err(E2eeError::CryptoFailure("aead ciphertext shorter than tag"));
    }
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, key.as_bytes())
        .map_err(|_| E2eeError::CryptoFailure("aead key init"))?;
    let less_safe = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(*nonce_bytes);
    let mut buffer = ciphertext_and_tag.to_vec();
    let Ok(plain) = less_safe.open_in_place(nonce, Aad::from(aad), &mut buffer) else {
        buffer.zeroize();
        return Err(E2eeError::CryptoFailure("aead open auth failed"));
    };
    let plain_len = plain.len();
    buffer.truncate(plain_len);
    Ok(Redacted::new(buffer))
}

/// Encodes bytes as standard base64.
#[must_use]
pub fn encode_b64(bytes: &[u8]) -> String {
    BASE64_STD.encode(bytes)
}

/// Decodes standard base64 into a `Vec<u8>`.
pub fn decode_b64_vec(encoded: &str) -> Result<Vec<u8>, E2eeError> {
    BASE64_STD
        .decode(encoded)
        .map_err(|_| E2eeError::InvalidEnvelope("invalid base64"))
}

/// Decodes standard base64 into a fixed-size byte array.
pub fn decode_b64_fixed<const N: usize>(encoded: &str) -> Result<[u8; N], E2eeError> {
    let raw = decode_b64_vec(encoded)?;
    raw.try_into()
        .map_err(|_| E2eeError::InvalidEnvelope("unexpected decoded length"))
}

//! `SFrame` end-to-end media frame encryption (`ChaCha20-Poly1305` + `HKDF-SHA256`, cleartext
//! header for zero-decryption SFU routing, 128-frame anti-replay window) (`US-033` AC#1, `ADR-010`).

use std::collections::BTreeMap;
use std::fmt;

use zeroize::{Zeroize, ZeroizeOnDrop};

use super::crypto::{
    AEAD_NONCE_LEN, Redacted, SecretKey32, aead_open, aead_seal, encode_b64, hkdf_sha256_expand,
};
use super::error::E2eeError;
use super::sframe_header::{ReplayWindow, compute_sframe_nonce, encode_sframe_header};
pub use super::sframe_header::{SFRAME_REPLAY_WINDOW_SIZE, SframeHeader, parse_sframe_header};

/// Maximum permitted `SFrame` encoded packet size (2 MiB, covers high-res video keyframes).
pub const MAX_SFRAME_PACKET_BYTES: usize = 2 * 1024 * 1024;

const SFRAME_KEY_INFO_PREFIX: &[u8] = b"chat-sframe-v1-key:";
const SFRAME_SALT_INFO_PREFIX: &[u8] = b"chat-sframe-v1-salt:";

/// Derived symmetric key material for a single SFU room `(epoch, key_id)`.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SframeKeyMaterial {
    #[zeroize(skip)]
    pub room_id: String,
    #[zeroize(skip)]
    pub epoch: u32,
    #[zeroize(skip)]
    pub key_id: u32,
    cipher_key: SecretKey32,
    salt: [u8; AEAD_NONCE_LEN],
}

impl SframeKeyMaterial {
    /// Exports base64-encoded 32-byte symmetric key for FRB boundary (`api-design.md` §4.2).
    #[must_use]
    pub fn key_b64(&self) -> String {
        encode_b64(self.cipher_key.as_bytes())
    }

    /// Borrows the derived 32-byte `ChaCha20-Poly1305` key.
    #[must_use]
    pub const fn cipher_key(&self) -> &SecretKey32 {
        &self.cipher_key
    }

    /// Borrows the derived 12-byte XOR nonce salt.
    #[must_use]
    pub const fn salt(&self) -> &[u8; AEAD_NONCE_LEN] {
        &self.salt
    }
}

impl fmt::Debug for SframeKeyMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SframeKeyMaterial")
            .field("room_id", &self.room_id)
            .field("epoch", &self.epoch)
            .field("key_id", &self.key_id)
            .field("cipher_key", &"[REDACTED]")
            .field("salt", &"[REDACTED]")
            .finish()
    }
}

/// Derives per-epoch `SFrame` `ChaCha20-Poly1305` key and 12-byte nonce salt via `HKDF-SHA256`.
pub fn derive_sframe_key_material(
    base_secret: &SecretKey32,
    room_id: &str,
    epoch: u32,
    key_id: u32,
) -> Result<SframeKeyMaterial, E2eeError> {
    if room_id.trim().is_empty() || epoch == 0 {
        return Err(E2eeError::SframeInvalidFrame("invalid room_id or epoch"));
    }
    let mut salt_input = Vec::with_capacity(room_id.len() + 4);
    salt_input.extend_from_slice(room_id.as_bytes());
    salt_input.extend_from_slice(&epoch.to_be_bytes());

    let mut key_info = Vec::with_capacity(SFRAME_KEY_INFO_PREFIX.len() + 4);
    key_info.extend_from_slice(SFRAME_KEY_INFO_PREFIX);
    key_info.extend_from_slice(&key_id.to_be_bytes());

    let mut nonce_info = Vec::with_capacity(SFRAME_SALT_INFO_PREFIX.len() + 4);
    nonce_info.extend_from_slice(SFRAME_SALT_INFO_PREFIX);
    nonce_info.extend_from_slice(&key_id.to_be_bytes());

    let key_bytes = hkdf_sha256_expand::<32>(Some(&salt_input), base_secret.as_bytes(), &key_info)?;
    let salt_bytes = hkdf_sha256_expand::<AEAD_NONCE_LEN>(
        Some(&salt_input),
        base_secret.as_bytes(),
        &nonce_info,
    )?;

    Ok(SframeKeyMaterial {
        room_id: room_id.to_owned(),
        epoch,
        key_id,
        cipher_key: SecretKey32::from_bytes(key_bytes),
        salt: salt_bytes,
    })
}

/// Stateful sender-side `SFrame` media frame encryptor with strictly monotonic counter.
#[derive(Debug)]
pub struct SframeEncryptor {
    material: SframeKeyMaterial,
    next_counter: u64,
}

impl SframeEncryptor {
    /// Creates an encryptor bound to `material`, starting frame counters at `0`.
    #[must_use]
    pub const fn new(material: SframeKeyMaterial) -> Self {
        Self {
            material,
            next_counter: 0,
        }
    }

    /// Replaces the active key material (e.g. on group membership rotation) and resets counter.
    pub fn rotate_key(&mut self, next_material: SframeKeyMaterial) {
        self.material = next_material;
        self.next_counter = 0;
    }

    /// Encrypts a raw audio/video media frame, prepending the cleartext `SFrame` header.
    pub fn encrypt_frame(&mut self, plaintext_frame: &[u8]) -> Result<Vec<u8>, E2eeError> {
        if plaintext_frame.len() > MAX_SFRAME_PACKET_BYTES {
            return Err(E2eeError::SframeInvalidFrame(
                "media frame exceeds max size",
            ));
        }
        let counter = self.next_counter;
        let next = counter
            .checked_add(1)
            .ok_or(E2eeError::SframeInvalidFrame("sframe counter exhausted"))?;
        let header_bytes = encode_sframe_header(self.material.key_id, counter);
        let nonce = compute_sframe_nonce(&self.material.salt, counter);
        let ciphertext = aead_seal(
            &self.material.cipher_key,
            &nonce,
            &header_bytes,
            plaintext_frame,
        )?;
        self.next_counter = next;

        let mut packet = Vec::with_capacity(header_bytes.len().saturating_add(ciphertext.len()));
        packet.extend_from_slice(&header_bytes);
        packet.extend_from_slice(&ciphertext);
        Ok(packet)
    }

    /// Returns the next frame counter that will be assigned.
    #[must_use]
    pub const fn next_counter(&self) -> u64 {
        self.next_counter
    }
}

/// Receiver-side `SFrame` media frame decryptor supporting multiple `key_id`s & anti-replay.
#[derive(Debug, Default)]
pub struct SframeDecryptor {
    keys: BTreeMap<u32, (SframeKeyMaterial, ReplayWindow)>,
}

impl SframeDecryptor {
    /// Creates an empty `SFrame` decryptor.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Installs or rotates key material for `material.key_id` with a fresh replay window.
    pub fn set_key(&mut self, material: SframeKeyMaterial) {
        self.keys
            .insert(material.key_id, (material, ReplayWindow::default()));
    }

    /// Removes key material for `key_id` (e.g. when a peer leaves or is kicked).
    pub fn remove_key(&mut self, key_id: u32) {
        self.keys.remove(&key_id);
    }

    /// Authenticates and decrypts an `SFrame` packet, enforcing sliding-window replay protection.
    ///
    /// Replay state is updated ONLY after AEAD verification succeeds so spoofed packets
    /// cannot advance the window and `DoS` legitimate frames.
    pub fn decrypt_frame(&mut self, packet: &[u8]) -> Result<Redacted<Vec<u8>>, E2eeError> {
        if packet.len() > MAX_SFRAME_PACKET_BYTES {
            return Err(E2eeError::SframeInvalidFrame("packet exceeds max size"));
        }
        let header = parse_sframe_header(packet)?;
        let (material, window) = self
            .keys
            .get_mut(&header.key_id)
            .ok_or(E2eeError::SframeInvalidFrame("unknown sframe key_id"))?;
        if !window.check(header.counter) {
            return Err(E2eeError::ReplayDetected {
                key_id: header.key_id,
                counter: header.counter,
            });
        }
        let header_bytes = packet
            .get(..header.header_len)
            .ok_or(E2eeError::SframeInvalidFrame("truncated header"))?;
        let ciphertext = packet
            .get(header.header_len..)
            .ok_or(E2eeError::SframeInvalidFrame("truncated payload"))?;
        let nonce = compute_sframe_nonce(&material.salt, header.counter);
        let plaintext = aead_open(&material.cipher_key, &nonce, header_bytes, ciphertext)?;
        window.record(header.counter);
        Ok(plaintext)
    }
}

#[cfg(test)]
#[path = "sframe_tests.rs"]
mod tests;

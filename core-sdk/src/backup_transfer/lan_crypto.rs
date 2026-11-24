//! `X25519` + `HKDF-SHA256` + `SAS` + `CHACHA20_POLY1305` cryptography and QR pairing codec
//! for direct LAN history transfer (`US-032` AC#3, `ADR-010`).

use std::fmt;
use std::net::{IpAddr, SocketAddr};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use curve25519_dalek::constants::X25519_BASEPOINT;
use curve25519_dalek::montgomery::MontgomeryPoint;
use hkdf::Hkdf;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop};

use super::BackupTransferError;

const QR_URI_PREFIX: &str = "chat-lan://v1/";
const LAN_PAIRING_VERSION: u32 = 1;

/// Maximum permitted length of a LAN transfer `session_id` (`SEC-G4-H02`).
pub const MAX_LAN_SESSION_ID_LEN: usize = 64;
/// Minimum permitted LAN transfer chunk size (`4 KiB`).
pub const MIN_LAN_CHUNK_SIZE_BYTES: u32 = 4_096;
/// Maximum permitted LAN transfer chunk size (`1 MiB`).
pub const MAX_LAN_CHUNK_SIZE_BYTES: u32 = 1_048_576;

/// Validates a LAN transfer `session_id`: length `1..=64` and strictly ASCII `[A-Za-z0-9_-]`.
///
/// Rejects path separators (`/`, `\`), dot segments (`.`, `..`), NUL, whitespace, and any
/// non-ASCII byte to prevent `CWE-22` path traversal when constructing `.lan.part` paths.
pub fn validate_lan_session_id(session_id: &str) -> Result<(), BackupTransferError> {
    let valid_len = !session_id.is_empty() && session_id.len() <= MAX_LAN_SESSION_ID_LEN;
    let valid_chars = session_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid_len || !valid_chars {
        return Err(BackupTransferError::InvalidInput(
            "session_id must be 1..=64 ASCII [A-Za-z0-9_-] characters".to_owned(),
        ));
    }
    Ok(())
}

/// Ephemeral `X25519` keypair used for one LAN QR transfer session (zeroized on drop).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct EphemeralKeyPair {
    secret: [u8; 32],
    #[zeroize(skip)]
    public: [u8; 32],
}

impl fmt::Debug for EphemeralKeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EphemeralKeyPair")
            .field("public_hex", &hex::encode(self.public))
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

impl EphemeralKeyPair {
    /// Generates a fresh ephemeral `X25519` keypair from `ring::rand::SystemRandom`.
    pub fn generate() -> Result<Self, BackupTransferError> {
        let rng = SystemRandom::new();
        let mut secret = [0_u8; 32];
        rng.fill(&mut secret).map_err(|_| {
            BackupTransferError::AuthenticationFailed("CSPRNG failed for X25519 key".to_owned())
        })?;
        let public = X25519_BASEPOINT.mul_clamped(secret).to_bytes();
        Ok(Self { secret, public })
    }

    /// Returns the 32-byte `X25519` public key.
    #[must_use]
    pub const fn public_bytes(&self) -> &[u8; 32] {
        &self.public
    }

    /// Computes `X25519` Diffie-Hellman shared secret and rejects low-order all-zero points.
    pub fn diffie_hellman(&self, peer_public: &[u8; 32]) -> Result<[u8; 32], BackupTransferError> {
        let shared = MontgomeryPoint(*peer_public)
            .mul_clamped(self.secret)
            .to_bytes();
        if shared.iter().all(|&b| b == 0) {
            return Err(BackupTransferError::AuthenticationFailed(
                "invalid low-order X25519 peer public key".to_owned(),
            ));
        }
        Ok(shared)
    }
}

/// QR pairing payload displayed on Device A and scanned by Device B (`US-032` AC#3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrPairingPayload {
    pub version: u32,
    pub session_id: String,
    pub lan_addr: String,
    pub sender_x25519_pub_hex: String,
    pub session_nonce_hex: String,
    pub chunk_size_bytes: u32,
    pub total_chunks: u32,
    pub total_bytes: u64,
    pub archive_sha256_hex: String,
}

impl QrPairingPayload {
    /// Encodes the pairing payload into a compact QR URI (`chat-lan://v1/<base64url>`).
    pub fn to_qr_uri(&self) -> Result<String, BackupTransferError> {
        self.validate()?;
        let json = serde_json::to_vec(self)
            .map_err(|err| BackupTransferError::Serialization(err.to_string()))?;
        let encoded = URL_SAFE_NO_PAD.encode(json);
        Ok(format!("{QR_URI_PREFIX}{encoded}"))
    }

    /// Decodes and validates a scanned QR URI (`chat-lan://v1/<base64url>`).
    pub fn from_qr_uri(uri: &str) -> Result<Self, BackupTransferError> {
        let b64 = uri.strip_prefix(QR_URI_PREFIX).ok_or_else(|| {
            BackupTransferError::InvalidInput("QR URI must start with chat-lan://v1/".to_owned())
        })?;
        let raw = URL_SAFE_NO_PAD.decode(b64).map_err(|err| {
            BackupTransferError::InvalidInput(format!("invalid QR base64 payload: {err}"))
        })?;
        let payload: Self = serde_json::from_slice(&raw)
            .map_err(|err| BackupTransferError::Serialization(err.to_string()))?;
        payload.validate()?;
        Ok(payload)
    }

    /// Parses the sender's 32-byte `X25519` public key from `sender_x25519_pub_hex`.
    pub fn sender_public_bytes(&self) -> Result<[u8; 32], BackupTransferError> {
        decode_fixed_hex::<32>(&self.sender_x25519_pub_hex, "sender_x25519_pub_hex")
    }

    /// Parses the 16-byte session nonce from `session_nonce_hex`.
    pub fn session_nonce_bytes(&self) -> Result<[u8; 16], BackupTransferError> {
        decode_fixed_hex::<16>(&self.session_nonce_hex, "session_nonce_hex")
    }

    /// Validates all security invariants of a LAN QR pairing payload (`SEC-G4-H02`).
    pub fn validate(&self) -> Result<(), BackupTransferError> {
        if self.version != LAN_PAIRING_VERSION {
            return Err(BackupTransferError::InvalidInput(format!(
                "unsupported LAN QR version {}",
                self.version
            )));
        }
        validate_lan_session_id(&self.session_id)?;
        validate_lan_socket_addr(&self.lan_addr)?;
        if !(MIN_LAN_CHUNK_SIZE_BYTES..=MAX_LAN_CHUNK_SIZE_BYTES).contains(&self.chunk_size_bytes) {
            return Err(BackupTransferError::InvalidInput(format!(
                "chunk_size_bytes {} outside {MIN_LAN_CHUNK_SIZE_BYTES}..={MAX_LAN_CHUNK_SIZE_BYTES}",
                self.chunk_size_bytes
            )));
        }
        if self.total_chunks == 0 {
            return Err(BackupTransferError::InvalidInput(
                "QR payload total_chunks must be > 0".to_owned(),
            ));
        }
        let _ = self.sender_public_bytes()?;
        let _ = self.session_nonce_bytes()?;
        Ok(())
    }
}

/// Derived LAN transfer AEAD session key and MITM-verifying 6-digit SAS code.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct LanSessionKeys {
    chunk_key: [u8; 32],
    #[zeroize(skip)]
    sas_code: String,
}

impl fmt::Debug for LanSessionKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LanSessionKeys")
            .field("sas_code", &self.sas_code)
            .field("chunk_key", &"[REDACTED]")
            .finish()
    }
}

impl LanSessionKeys {
    /// Derives `CHACHA20_POLY1305` chunk key and 6-digit SAS code (`XXX-YYY`) from the
    /// `X25519` shared secret and full handshake transcript (`HKDF-SHA256`).
    pub fn derive(
        mut shared_secret: [u8; 32],
        session_id: &str,
        session_nonce: &[u8; 16],
        sender_pub: &[u8; 32],
        receiver_pub: &[u8; 32],
    ) -> Result<Self, BackupTransferError> {
        let mut info = Vec::with_capacity(24 + session_id.len());
        info.extend_from_slice(b"chat-lan-transfer-v1|");
        info.extend_from_slice(session_id.as_bytes());

        let hkdf = Hkdf::<Sha256>::new(Some(session_nonce), &shared_secret);
        shared_secret.zeroize();

        let mut chunk_key = [0_u8; 32];
        hkdf.expand(&info, &mut chunk_key).map_err(|_| {
            chunk_key.zeroize();
            BackupTransferError::AuthenticationFailed("HKDF expand failed for LAN key".to_owned())
        })?;

        let mut sas_hash = Sha256::new();
        sas_hash.update(b"chat-lan-sas-v1|");
        sas_hash.update(session_id.as_bytes());
        sas_hash.update(session_nonce);
        sas_hash.update(sender_pub);
        sas_hash.update(receiver_pub);
        let digest = sas_hash.finalize();

        let mut num_bytes = [0_u8; 4];
        if let Some(first_four) = digest.get(0..4) {
            num_bytes.copy_from_slice(first_four);
        }
        let code_num = u32::from_be_bytes(num_bytes) % 1_000_000;
        let sas_code = format!("{:03}-{:03}", code_num / 1000, code_num % 1000);

        Ok(Self {
            chunk_key,
            sas_code,
        })
    }

    /// Returns the 6-digit Short Authentication String (`"XXX-YYY"`) shown on both devices.
    #[must_use]
    pub fn sas_code(&self) -> &str {
        &self.sas_code
    }

    /// Seals one LAN transfer chunk with `CHACHA20_POLY1305` bound to `(session_id, chunk_idx)`.
    pub fn seal_chunk(
        &self,
        session_id: &str,
        chunk_idx: u32,
        total_chunks: u32,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, BackupTransferError> {
        let key = self.build_aead_key()?;
        let mut in_out = plaintext.to_vec();
        let aad = lan_chunk_aad(session_id, chunk_idx, total_chunks);
        key.seal_in_place_append_tag(lan_chunk_nonce(chunk_idx), Aad::from(&aad), &mut in_out)
            .map_err(|_| {
                BackupTransferError::AuthenticationFailed("LAN chunk AEAD seal failed".to_owned())
            })?;
        Ok(in_out)
    }

    /// Decrypts and authenticates one LAN transfer chunk.
    pub fn open_chunk(
        &self,
        session_id: &str,
        chunk_idx: u32,
        total_chunks: u32,
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, BackupTransferError> {
        let key = self.build_aead_key()?;
        let mut buf = ciphertext.to_vec();
        let aad = lan_chunk_aad(session_id, chunk_idx, total_chunks);
        let plain = key
            .open_in_place(lan_chunk_nonce(chunk_idx), Aad::from(&aad), &mut buf)
            .map_err(|_| {
                BackupTransferError::AuthenticationFailed(
                    "LAN chunk AEAD authentication failed".to_owned(),
                )
            })?;
        Ok(plain.to_vec())
    }

    fn build_aead_key(&self) -> Result<LessSafeKey, BackupTransferError> {
        let unbound = UnboundKey::new(&CHACHA20_POLY1305, &self.chunk_key).map_err(|_| {
            BackupTransferError::AuthenticationFailed("invalid LAN AEAD key".to_owned())
        })?;
        Ok(LessSafeKey::new(unbound))
    }
}

fn lan_chunk_nonce(chunk_idx: u32) -> Nonce {
    let mut bytes = [0_u8; 12];
    bytes[0..4].copy_from_slice(b"LAN1");
    bytes[4..12].copy_from_slice(&u64::from(chunk_idx).to_le_bytes());
    Nonce::assume_unique_for_key(bytes)
}

fn lan_chunk_aad(session_id: &str, chunk_idx: u32, total_chunks: u32) -> Vec<u8> {
    let mut aad = Vec::with_capacity(session_id.len() + 8);
    aad.extend_from_slice(session_id.as_bytes());
    aad.extend_from_slice(&chunk_idx.to_le_bytes());
    aad.extend_from_slice(&total_chunks.to_le_bytes());
    aad
}

fn validate_lan_socket_addr(raw: &str) -> Result<SocketAddr, BackupTransferError> {
    let addr: SocketAddr = raw.parse().map_err(|_| {
        BackupTransferError::InvalidInput("lan_addr must be a valid IP:port SocketAddr".to_owned())
    })?;
    if addr.port() == 0 || !is_allowed_lan_ip(addr.ip()) {
        return Err(BackupTransferError::InvalidInput(
            "lan_addr must target a non-zero port on a local/LAN IP address".to_owned(),
        ));
    }
    Ok(addr)
}

fn is_allowed_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_unspecified() && (v4.is_private() || v4.is_link_local() || v4.is_loopback())
        }
        IpAddr::V6(v6) => {
            if v6.is_unspecified() {
                return false;
            }
            if v6.is_loopback() {
                return true;
            }
            let first = v6.segments().first().copied().unwrap_or(0);
            let is_ula = (first & 0xfe00) == 0xfc00;
            let is_link_local = (first & 0xffc0) == 0xfe80;
            is_ula || is_link_local
        }
    }
}

fn decode_fixed_hex<const N: usize>(
    raw: &str,
    field: &str,
) -> Result<[u8; N], BackupTransferError> {
    let bytes = hex::decode(raw)
        .map_err(|err| BackupTransferError::InvalidInput(format!("bad hex for {field}: {err}")))?;
    bytes
        .try_into()
        .map_err(|_| BackupTransferError::InvalidInput(format!("{field} must decode to {N} bytes")))
}

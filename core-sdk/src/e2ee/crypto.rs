//! Safe-Rust cryptographic key wrappers, `SystemRandom` CSPRNG, `X25519` & `Ed25519`
//! (`ADR-010`, `SEC-G2-L02`).

use std::fmt;
use std::hint::black_box;

use curve25519_dalek::constants::X25519_BASEPOINT;
use curve25519_dalek::montgomery::MontgomeryPoint;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use ring::rand::{SecureRandom as _, SystemRandom};
use zeroize::{Zeroize, ZeroizeOnDrop};

pub use super::aead::{
    AEAD_NONCE_LEN, AEAD_TAG_LEN, aead_open, aead_seal, decode_b64_fixed, decode_b64_vec,
    encode_b64, hkdf_sha256_expand, hkdf_sha256_pair,
};
use super::error::E2eeError;

/// Zero-PII secret wrapper: redacts `Debug`/`Display` and zeroes memory on `Drop`.
#[derive(Clone)]
pub struct Redacted<T: Zeroize>(T);

impl<T: Zeroize> Redacted<T> {
    /// Wraps sensitive data so it cannot leak through formatting or logs.
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// Exposes the underlying secret at the exact point of cryptographic use.
    #[must_use]
    pub const fn expose(&self) -> &T {
        &self.0
    }
}

impl<T: Zeroize> Zeroize for Redacted<T> {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize> Drop for Redacted<T> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl<T: Zeroize> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl<T: Zeroize + PartialEq> PartialEq for Redacted<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T: Zeroize + Eq> Eq for Redacted<T> {}

/// Fixed 32-byte cryptographic secret with constant-time equality, `ZeroizeOnDrop` & redaction.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretKey32([u8; 32]);

impl SecretKey32 {
    /// Wraps a 32-byte key buffer.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Generates a 32-byte secret key from the OS CSPRNG (`ring::rand::SystemRandom`).
    pub fn random() -> Result<Self, E2eeError> {
        Ok(Self(fill_random_array::<32>()?))
    }

    /// Borrows the raw 32-byte secret material.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for SecretKey32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretKey32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl PartialEq for SecretKey32 {
    fn eq(&self, other: &Self) -> bool {
        constant_time_eq_32(&self.0, &other.0)
    }
}

impl Eq for SecretKey32 {}

/// X25519 Diffie-Hellman key pair with zeroized secret scalar.
#[derive(Clone)]
pub struct X25519KeyPair {
    secret: SecretKey32,
    public: [u8; 32],
}

impl X25519KeyPair {
    /// Generates a fresh X25519 key pair using `ring::rand::SystemRandom`.
    pub fn generate() -> Result<Self, E2eeError> {
        let secret = SecretKey32::random()?;
        Ok(Self::from_secret(secret))
    }

    /// Constructs a key pair from a 32-byte private scalar.
    #[must_use]
    pub fn from_secret(secret: SecretKey32) -> Self {
        let public = X25519_BASEPOINT.mul_clamped(*secret.as_bytes()).to_bytes();
        Self { secret, public }
    }

    /// Returns the 32-byte Montgomery public key.
    #[must_use]
    pub const fn public_bytes(&self) -> &[u8; 32] {
        &self.public
    }

    /// Returns the redacted private scalar.
    #[must_use]
    pub const fn secret(&self) -> &SecretKey32 {
        &self.secret
    }

    /// Computes X25519 Diffie-Hellman shared secret, rejecting low-order points (RFC 7748).
    pub fn diffie_hellman(&self, peer_public: &[u8; 32]) -> Result<SecretKey32, E2eeError> {
        x25519_dh(&self.secret, peer_public)
    }
}

impl fmt::Debug for X25519KeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("X25519KeyPair")
            .field("secret", &"[REDACTED]")
            .field("public_hex_prefix", &hex_prefix(&self.public))
            .finish()
    }
}

/// Ed25519 identity/signing key pair with zeroized 32-byte seed.
#[derive(Clone)]
pub struct Ed25519KeyPair {
    secret: SecretKey32,
    public: [u8; 32],
}

impl Ed25519KeyPair {
    /// Generates a fresh Ed25519 signing key pair using `ring::rand::SystemRandom`.
    pub fn generate() -> Result<Self, E2eeError> {
        let secret = SecretKey32::random()?;
        Ok(Self::from_secret(secret))
    }

    /// Constructs an Ed25519 key pair from a 32-byte seed.
    #[must_use]
    pub fn from_secret(secret: SecretKey32) -> Self {
        let signing_key = SigningKey::from_bytes(secret.as_bytes());
        let public = signing_key.verifying_key().to_bytes();
        Self { secret, public }
    }

    /// Returns the 32-byte Ed25519 verifying key.
    #[must_use]
    pub const fn public_bytes(&self) -> &[u8; 32] {
        &self.public
    }

    /// Returns the redacted 32-byte private seed.
    #[must_use]
    pub const fn secret(&self) -> &SecretKey32 {
        &self.secret
    }

    /// Signs `message` deterministically using Ed25519.
    #[must_use]
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        let signing_key = SigningKey::from_bytes(self.secret.as_bytes());
        signing_key.sign(message).to_bytes()
    }
}

impl fmt::Debug for Ed25519KeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ed25519KeyPair")
            .field("secret", &"[REDACTED]")
            .field("public_hex_prefix", &hex_prefix(&self.public))
            .finish()
    }
}

/// Fills a fixed-size array with cryptographically secure OS random bytes (`SystemRandom`).
pub fn fill_random_array<const N: usize>() -> Result<[u8; N], E2eeError> {
    let mut out = [0_u8; N];
    let rng = SystemRandom::new();
    rng.fill(&mut out).map_err(|_| E2eeError::RngFailure)?;
    Ok(out)
}

/// Generates a non-zero random `u32` registration identifier using CSPRNG.
pub fn random_nonzero_u32() -> Result<u32, E2eeError> {
    for _ in 0..8 {
        let bytes = fill_random_array::<4>()?;
        let candidate = u32::from_be_bytes(bytes) & 0x3FFF_FFFF;
        if candidate > 0 {
            return Ok(candidate);
        }
    }
    Err(E2eeError::RngFailure)
}

/// Computes X25519 shared secret and rejects all-zero low-order outputs (RFC 7748 §6.1).
pub fn x25519_dh(secret: &SecretKey32, peer_public: &[u8; 32]) -> Result<SecretKey32, E2eeError> {
    let shared = MontgomeryPoint(*peer_public)
        .mul_clamped(*secret.as_bytes())
        .to_bytes();
    if constant_time_eq_32(&shared, &[0_u8; 32]) {
        return Err(E2eeError::InvalidPublicKey);
    }
    Ok(SecretKey32::from_bytes(shared))
}

/// Strictly verifies an Ed25519 signature (rejects malleable signatures).
pub fn verify_ed25519(
    public_key: &[u8; 32],
    message: &[u8],
    signature_bytes: &[u8; 64],
) -> Result<(), E2eeError> {
    let verifying_key =
        VerifyingKey::from_bytes(public_key).map_err(|_| E2eeError::InvalidPublicKey)?;
    let signature = Signature::from_bytes(signature_bytes);
    verifying_key
        .verify_strict(message, &signature)
        .map_err(|_| E2eeError::InvalidPreKeySignature)
}

fn constant_time_eq_32(lhs: &[u8; 32], rhs: &[u8; 32]) -> bool {
    let mut diff = 0_u8;
    for (&a, &b) in lhs.iter().zip(rhs.iter()) {
        diff |= a ^ b;
    }
    black_box(diff) == 0
}

fn hex_prefix(bytes: &[u8; 32]) -> String {
    let prefix = bytes.get(..4).unwrap_or(&[]);
    hex::encode(prefix)
}

#[cfg(test)]
#[path = "crypto_tests.rs"]
mod tests;

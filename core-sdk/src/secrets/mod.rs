//! 5-OS `SecretStore` trait (Desktop `keyring` + RAM fallback + Mobile bridge + `Zeroize`)
//! (`WP-04`, `US-005`, `coding-standards.md` §3.1 #5 & §5).

mod desktop;
mod mobile;

use std::fmt;

use thiserror::Error;
use zeroize::{Zeroize, ZeroizeOnDrop};

pub use desktop::KeyringSecretStore;
pub use mobile::{MobileCallbackSecretStore, MobileSecretPersistCallback};

/// Default OS credential service identifier for `core-sdk`.
pub const DEFAULT_SECRET_SERVICE: &str = "chat-videocall-core-sdk";

/// Canonical key for the rotating Refresh Token stored in the OS Keychain / Keystore.
pub const KEY_REFRESH_TOKEN: &str = "refresh_token";

/// Canonical key for the 32-byte `SQLCipher` database encryption key (GĐ4 `encrypted-db`).
pub const KEY_DB_ENCRYPTION_HEX: &str = "db_encryption_key_hex";

/// Zero-PII secret string wrapper: redacts `Debug`/`Display` and zeroes heap memory on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretString(String);

impl SecretString {
    /// Wraps a sensitive string value.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Exposes the underlying secret string at the exact point of cryptographic/storage use.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Returns `true` if the secret string is empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl PartialEq for SecretString {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for SecretString {}

/// Zero-PII secret byte buffer wrapper: redacts `Debug` and zeroes RAM on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    /// Wraps sensitive bytes.
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// Exposes the underlying secret bytes at the exact point of cryptographic use.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Active persistence backend used by a [`SecretStore`] instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretBackendKind {
    /// Native OS Keychain / Credential Manager / Secret Service via `keyring`.
    OsKeychain,
    /// Ephemeral RAM-only fallback when the OS Secret Service daemon is missing (e.g. headless Linux).
    VolatileMemoryFallback,
    /// Mobile native bridge (iOS Keychain / Android Keystore via Flutter callback hook).
    MobileCallback,
}

/// Errors returned by [`SecretStore`] implementations.
#[derive(Debug, Error)]
pub enum SecretError {
    /// Secret key identifier was empty or invalid.
    #[error("invalid secret key: {0}")]
    InvalidKey(String),

    /// Underlying OS keyring backend failed unexpectedly.
    #[error("secret store backend error: {0}")]
    Backend(String),

    /// Internal mutex synchronization failure.
    #[error("secret store lock poisoned")]
    LockPoisoned,
}

/// Cross-platform secure credential store contract (`US-005`, `ADR-002`).
pub trait SecretStore: Send + Sync + fmt::Debug {
    /// Reports which backend is currently active.
    fn backend_kind(&self) -> SecretBackendKind;

    /// Returns `true` if secrets persist across process restarts.
    fn is_persistent(&self) -> bool {
        self.backend_kind() != SecretBackendKind::VolatileMemoryFallback
    }

    /// Stores or overwrites a secret under `key`.
    fn set_secret(&self, key: &str, value: &SecretString) -> Result<(), SecretError>;

    /// Retrieves a secret by `key`, returning `Ok(None)` if absent.
    fn get_secret(&self, key: &str) -> Result<Option<SecretString>, SecretError>;

    /// Deletes a secret by `key` (idempotent if already absent).
    fn delete_secret(&self, key: &str) -> Result<(), SecretError>;
}

pub(super) fn validate_secret_key(key: &str) -> Result<(), SecretError> {
    if key.trim().is_empty() {
        return Err(SecretError::InvalidKey(
            "secret key must not be empty".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;

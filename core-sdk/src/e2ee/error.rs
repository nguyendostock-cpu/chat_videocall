//! Structured E2EE errors and `DecryptionDesync` recovery types (`US-033` AC#3–AC#4).

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::crypto::Redacted;

/// Canonical state marker matching `api-design.md` §4.2 & `database-design.md` §2.3.
pub const E2EE_STATE_DECRYPTION_DESYNC: &str = "DECRYPTION_DESYNC";

/// Zero-PII error type for all `core-sdk/src/e2ee` protocol, `SFrame`, and spool operations.
#[derive(Debug, Error)]
pub enum E2eeError {
    /// Operating-system CSPRNG failed to supply random bytes.
    #[error("csprng failure")]
    RngFailure,

    /// Symmetric/asymmetric cryptographic primitive failed.
    #[error("cryptographic operation failed: {0}")]
    CryptoFailure(&'static str),

    /// Public key bytes were malformed or a low-order Curve25519 point.
    #[error("invalid public key material")]
    InvalidPublicKey,

    /// Signed `PreKey` Ed25519 signature verification failed (`api-design.md` §3.2 G).
    #[error("invalid signed prekey signature")]
    InvalidPreKeySignature,

    /// Encoded `E2eeCipherEnvelope` exceeded `MAX_E2EE_CIPHERTEXT_BYTES` (`32 KiB`).
    #[error("e2ee envelope size {size} exceeds max {max} bytes")]
    EnvelopeTooLarge { size: usize, max: usize },

    /// Wire envelope schema version is unsupported.
    #[error("unsupported e2ee envelope version {0}")]
    UnsupportedEnvelopeVersion(u32),

    /// Envelope payload failed structural or base64 validation.
    #[error("invalid e2ee envelope: {0}")]
    InvalidEnvelope(&'static str),

    /// Peer identity key changed and has not yet been acknowledged by the user (`US-033` AC#3).
    #[error("peer identity key change unacknowledged")]
    KeyChangeUnacknowledged {
        peer_user_id: String,
        peer_device_id: String,
    },

    /// Safety number fingerprint supplied to `mark_verified` did not match current peer key.
    #[error("safety number fingerprint mismatch")]
    FingerprintMismatch,

    /// Session is not in an active state (e.g. awaiting rekey after desync).
    #[error("e2ee session requires rekey before sending")]
    SessionRequiresRekey,

    /// Message counter jump exceeded bounded skipped-key budget (anti-DoS RAM cap).
    #[error("skipped message key jump {requested} exceeds cap {max}")]
    TooManySkippedKeys { requested: u32, max: usize },

    /// Attempted to store more One-Time `PreKeys` than the per-device cap (`200`).
    #[error("one-time prekey count {count} exceeds cap {max}")]
    OneTimePreKeyLimitExceeded { count: usize, max: usize },

    /// Referenced Signed `PreKey` or One-Time `PreKey` was not found in local key store.
    #[error("prekey id {0} not found")]
    PreKeyNotFound(u32),

    /// Sender key was missing for the target group/sender/generation.
    #[error("sender key not found for generation {key_generation}")]
    SenderKeyNotFound {
        conversation_id: String,
        sender_device_id: String,
        key_generation: u32,
    },

    /// `SFrame` media packet counter was replayed or fell behind the sliding window.
    #[error("sframe replay detected for key_id {key_id} counter {counter}")]
    ReplayDetected { key_id: u32, counter: u64 },

    /// `SFrame` frame bytes or header fields were malformed.
    #[error("invalid sframe packet: {0}")]
    SframeInvalidFrame(&'static str),

    /// Filesystem I/O failure while scanning or cleaning iOS NSE spool files.
    #[error("ios nse spool io error: {0}")]
    SpoolIo(#[from] std::io::Error),

    /// iOS NSE spool file exceeded limits or failed structural checks.
    #[error("ios nse spool payload invalid: {0}")]
    SpoolInvalid(&'static str),

    /// Local `SQLite` Single-Writer error during spool ingestion.
    #[error("local storage error during e2ee operation: {0}")]
    Storage(#[from] crate::storage::StorageError),
}

/// Categorized cause for a structured [`DecryptionDesync`] recovery event (`US-033` AC#4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DesyncReason {
    /// Local session or receiving chain key is missing.
    SessionMissing,
    /// AEAD authentication tag failed (session out of sync or tampered ciphertext).
    AeadAuthenticationFailed,
    /// Message counter exceeded allowed skipped-key window or was already consumed.
    CounterOutOfWindow,
    /// Group Sender Key for `(sender_device_id, key_generation)` is missing locally.
    SenderKeyMissing,
    /// Group Sender Key Ed25519 signature verification failed.
    InvalidSignature,
    /// Wire envelope failed scheme or field validation.
    MalformedEnvelope,
    /// Decrypted bytes were not valid UTF-8 when text was expected.
    InvalidUtf8Plaintext,
}

/// Structured recovery state returned when an E2EE packet cannot be decrypted (`US-033` AC#4).
///
/// Guarantees UI displays a "waiting for security key sync" status and triggers automatic
/// session re-establishment instead of rendering garbage characters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecryptionDesync {
    pub conversation_id: String,
    pub peer_user_id: String,
    pub peer_device_id: String,
    pub reason: DesyncReason,
    pub rekey_needed: bool,
    pub placeholder_state: String,
}

impl DecryptionDesync {
    /// Creates a structured desync record flagging automatic session rekeying.
    #[must_use]
    pub fn rekey_required(
        conversation_id: impl Into<String>,
        peer_user_id: impl Into<String>,
        peer_device_id: impl Into<String>,
        reason: DesyncReason,
    ) -> Self {
        Self {
            conversation_id: conversation_id.into(),
            peer_user_id: peer_user_id.into(),
            peer_device_id: peer_device_id.into(),
            reason,
            rekey_needed: true,
            placeholder_state: E2EE_STATE_DECRYPTION_DESYNC.to_owned(),
        }
    }
}

/// Outcome of decrypting an E2EE message envelope (`1-1` Double Ratchet or Group Sender Key).
pub enum MessageDecryptOutcome {
    /// Authenticated plaintext wrapped in a zeroizing, redacted container.
    Decrypted(Redacted<Vec<u8>>),
    /// Structured desync status instructing UI & transport to re-establish session keys.
    Desync(DecryptionDesync),
}

impl MessageDecryptOutcome {
    /// Converts decrypted bytes into a zeroizing UTF-8 [`Redacted<String>`], or returns a
    /// structured [`DecryptionDesync`] so invalid bytes never surface as garbage text.
    pub fn into_utf8_text(
        self,
        conversation_id: &str,
        peer_user_id: &str,
        peer_device_id: &str,
    ) -> Result<Redacted<String>, DecryptionDesync> {
        match self {
            Self::Decrypted(bytes) => match String::from_utf8(bytes.expose().clone()) {
                Ok(text) => Ok(Redacted::new(text)),
                Err(_) => Err(DecryptionDesync::rekey_required(
                    conversation_id,
                    peer_user_id,
                    peer_device_id,
                    DesyncReason::InvalidUtf8Plaintext,
                )),
            },
            Self::Desync(desync) => Err(desync),
        }
    }
}

impl fmt::Debug for MessageDecryptOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decrypted(_) => f.write_str("MessageDecryptOutcome::Decrypted([REDACTED])"),
            Self::Desync(desync) => f
                .debug_tuple("MessageDecryptOutcome::Desync")
                .field(desync)
                .finish(),
        }
    }
}

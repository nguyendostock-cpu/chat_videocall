//! Phase 4 Safe-Rust E2EE (`X3DH`, `Double Ratchet`, `Sender Keys`, 60-digit Safety Number,
//! Key Change, `DecryptionDesync`, `SFrame` & `ingest_ios_nse_spool`) (`WP-34`, `US-033`, `ADR-010`).

#![forbid(unsafe_code)]

pub mod aead;
pub mod crypto;
pub mod envelope;
pub mod error;
pub mod identity;
mod key_storage;
pub mod nse_spool;
pub mod prekeys;
pub mod ratchet;
pub mod sender_key_dist;
pub mod sender_keys;
pub mod sframe;
pub mod sframe_header;
pub mod skipped_keys;
pub mod x3dh;

/// Current `E2eeCipherEnvelope` wire schema version (`api-design.md` §2.3).
pub const E2EE_CIPHER_ENVELOPE_VERSION: u32 = 1;

/// Maximum permitted `e2ee_ciphertext` payload size in bytes (`32 KiB`).
pub const MAX_E2EE_CIPHERTEXT_BYTES: usize = 32_768;

/// Standard Safety Number digit length (12 groups of 5 digits, `US-033`).
pub const SAFETY_NUMBER_DIGITS: usize = 60;

/// File suffix written by the iOS Notification Service Extension in App Group (`ADR-010`).
pub const IOS_NSE_SPOOL_EXTENSION: &str = ".spool.enc";

pub use crypto::{Ed25519KeyPair, Redacted, SecretKey32, X25519KeyPair};
pub use envelope::{E2eeCipherEnvelope, E2eeCipherScheme, EnvelopeBuildInput, X3dhWireMetadata};
pub use error::{
    DecryptionDesync, DesyncReason, E2EE_STATE_DECRYPTION_DESYNC, E2eeError, MessageDecryptOutcome,
};
pub use identity::{
    IdentityDescriptor, IdentityTrustStore, KeyChangeEvent, PeerIdentityRecord,
    PeerIdentityTrustStatus, SafetyNumber, compute_safety_number,
};
pub use nse_spool::{
    IOS_NSE_SPOOL_MAGIC, IOS_NSE_SPOOL_VERSION, MAX_SPOOL_FILE_BYTES, MAX_SPOOL_FILES_PER_INGEST,
    NseSpoolEntry, NseSpoolIngestBatch, NseSpoolIngestReport, ingest_ios_nse_spool,
    ingest_ios_nse_spool_into_writer, seal_ios_nse_spool_file,
};
pub use prekeys::{
    DeviceKeyStore, IdentityKeyPair, MAX_ONE_TIME_PREKEYS, OneTimePreKeyPair, OneTimePreKeyPublic,
    PreKeyBundle, SignedPreKeyPair, SignedPreKeyPublic,
};
pub use ratchet::{
    DoubleRatchetSession, MAX_SKIP_MESSAGE_KEYS, MAX_SKIP_PER_MESSAGE, RatchetSessionMeta,
    RatchetSessionState, decrypt_ratchet_utf8,
};
pub use sender_keys::{GroupSenderKeyStore, SenderKeyDistribution, SenderKeyState};
pub use sframe::{
    MAX_SFRAME_PACKET_BYTES, SFRAME_REPLAY_WINDOW_SIZE, SframeDecryptor, SframeEncryptor,
    SframeHeader, SframeKeyMaterial, derive_sframe_key_material, parse_sframe_header,
};
pub use x3dh::{X3dhInitiatorOutput, X3dhResponderOutput, x3dh_initiate, x3dh_respond};

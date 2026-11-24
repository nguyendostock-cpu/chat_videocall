//! Phase 4 Safe-Rust E2EE (`X3DH`, `Double Ratchet`, `Sender Keys`, `SFrame`, iOS NSE spool).
//!
//! Pre-wired contract stub locked in `WP-32`; full implementation owned by `WP-34` (`US-033`).

/// Current `E2eeCipherEnvelope` wire schema version (`api-design.md` §2.3).
pub const E2EE_CIPHER_ENVELOPE_VERSION: u32 = 1;

/// Maximum permitted `e2ee_ciphertext` payload size in bytes (`32 KiB`).
pub const MAX_E2EE_CIPHERTEXT_BYTES: usize = 32_768;

/// Standard Safety Number digit length (12 groups of 5 digits, `US-033`).
pub const SAFETY_NUMBER_DIGITS: usize = 60;

/// File suffix written by the iOS Notification Service Extension in App Group (`ADR-010`).
pub const IOS_NSE_SPOOL_EXTENSION: &str = ".spool.enc";

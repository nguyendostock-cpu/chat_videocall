//! Phase 4 Encrypted Local Backup (AEAD) and LAN QR Resumable Transfer (`US-032`, `ADR-010`).
//!
//! Pre-wired contract stub locked in `WP-32`; full implementation owned by `WP-33`.

/// Fixed AEAD chunk size in bytes (`64 KiB`) for local encrypted backups (`ADR-010`).
pub const BACKUP_CHUNK_SIZE_BYTES: usize = 64 * 1024;

/// Fixed AEAD chunk size in bytes (`64 KiB`) for resumable LAN QR transfers (`ADR-010`).
pub const LAN_TRANSFER_CHUNK_SIZE_BYTES: usize = 64 * 1024;

/// Current encrypted local backup format version (`US-032`).
pub const BACKUP_FORMAT_VERSION: u32 = 1;

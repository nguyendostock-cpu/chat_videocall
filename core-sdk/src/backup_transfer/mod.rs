//! Phase 4 Encrypted Local Backup (AEAD) and LAN QR Resumable Transfer (`US-032`, `ADR-010`).

pub mod archive;
pub mod checkpoint_store;
pub mod lan_crypto;
mod lan_sender;
pub mod lan_transfer;
mod lan_wire;
pub mod local_backup;
mod local_backup_codec;

use thiserror::Error;

use crate::storage::StorageError;

pub use archive::{
    BACKUP_PAYLOAD_FORMAT_VERSION, BackupPayload, ExportedConversation, ExportedMessage,
    ExportedTombstone, ImportReport, extract_snapshot, merge_snapshot_into_db,
};
pub use checkpoint_store::{
    TransferCheckpoint, load_checkpoint, mark_checkpoint_status, rollback_transfer,
    upsert_checkpoint,
};
pub use lan_crypto::{
    EphemeralKeyPair, LanSessionKeys, MAX_LAN_CHUNK_SIZE_BYTES, MAX_LAN_SESSION_ID_LEN,
    MIN_LAN_CHUNK_SIZE_BYTES, QrPairingPayload, validate_lan_session_id,
};
pub use lan_transfer::{
    LanReceiveOptions, LanReceiveOutcome, LanSendOutcome, LanTransferSender,
    cancel_and_rollback_lan_transfer, detect_local_lan_ipv4, probe_lan_transfer_sas,
    receive_lan_transfer, receive_lan_transfer_with_keypair,
};
pub use lan_wire::LAN_SAS_PROBE_SENTINEL;
pub use local_backup::{
    BackupExportSummary, BackupKdfParams, export_encrypted_backup, import_encrypted_backup,
};

/// Fixed AEAD chunk size in bytes (`64 KiB`) for local encrypted backups (`ADR-010`).
pub const BACKUP_CHUNK_SIZE_BYTES: usize = 64 * 1024;

/// Fixed AEAD chunk size in bytes (`64 KiB`) for resumable LAN QR transfers (`ADR-010`).
pub const LAN_TRANSFER_CHUNK_SIZE_BYTES: usize = 64 * 1024;

/// Current encrypted local backup format version (`US-032`).
pub const BACKUP_FORMAT_VERSION: u32 = 1;

/// Unified error type for encrypted local backup and LAN QR resumable history transfer.
#[derive(Debug, Error)]
pub enum BackupTransferError {
    /// Underlying local `SQLite` storage error.
    #[error("storage error: {0}")]
    Storage(#[from] StorageError),

    /// Underlying `rusqlite` query error.
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// Filesystem or TCP socket I/O error.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// Serialization or deserialization error.
    #[error("serialization error: {0}")]
    Serialization(String),

    /// Invalid input parameter, QR URI, or protocol frame.
    #[error("invalid transfer input: {0}")]
    InvalidInput(String),

    /// Wrong passphrase, AEAD tag verification failure, or SAS mismatch.
    #[error("authentication failed: {0}")]
    AuthenticationFailed(String),

    /// Archive SHA-256 digest mismatch or truncated payload.
    #[error("integrity check failed: {0}")]
    IntegrityCheckFailed(String),

    /// Network timeout or unexpected peer disconnect during LAN transfer.
    #[error("lan transfer interrupted: {0}")]
    Interrupted(String),
}

#[cfg(test)]
#[path = "backup_transfer_tests.rs"]
mod tests;

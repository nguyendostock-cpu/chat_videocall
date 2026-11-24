//! Phase 4 Flat Zero-PII DTOs for Encrypted VFS, AEAD Backup, LAN QR Transfer, Low Storage,
//! E2EE/SFrame, iOS NSE Spool, Telemetry Opt-in, and QUIC/Geo-Region (`api-design.md` §4.2).

use std::fmt;

/// Local `SQLite` Encrypted VFS status (`US-032`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbEncryptionStatusDto {
    pub is_encrypted: bool,
    pub vfs_scheme: String,
    pub schema_version: u32,
    pub keymeta_verified: bool,
    pub is_locked: bool,
    pub message_count: u64,
}

/// Report returned after atomic Encrypt-in-Place migration (`US-032`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbEncryptionMigrationReportDto {
    pub migrated_from_plaintext: bool,
    pub pages_encrypted: u64,
    pub total_pages: u64,
    pub integrity_ok: bool,
    pub duration_ms: u64,
}

/// Report returned after exporting an AEAD encrypted local backup (`US-032`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupExportReportDto {
    pub archive_path: String,
    pub archive_size_bytes: u64,
    pub message_count: u64,
    pub sha256_hex: String,
}

/// Report returned after importing an AEAD encrypted local backup (`US-032`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupImportReportDto {
    pub imported_messages: u64,
    pub deduplicated_messages: u64,
    pub tombstones_applied: u64,
    pub fts_reindexed: bool,
}

/// Pairing session descriptor for LAN QR resumable history transfer (`US-032`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanTransferSessionDto {
    pub session_id: String,
    pub qr_payload: String,
    pub sas_code: String,
    pub listen_addr: String,
    pub total_chunks: u32,
    pub total_bytes: u64,
}

/// Chunk-level progress snapshot for LAN QR resumable transfer (`US-032`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanTransferProgressDto {
    pub session_id: String,
    pub direction: String,
    pub sas_code: String,
    pub completed_chunks: u32,
    pub total_chunks: u32,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub state: String,
    pub merged_messages: u64,
    pub deduplicated_messages: u64,
    pub tombstones_applied: u64,
}

/// Low-Storage `< 50 MiB` health and LRU media cache eviction report (`US-031` AC#3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoragePressureReportDto {
    pub available_bytes: u64,
    pub threshold_bytes: u64,
    pub low_storage_active: bool,
    pub freed_bytes: u64,
    pub remaining_cache_bytes: u64,
    pub text_messages_preserved: bool,
}

/// Device E2EE `PreKey` bundle initialization summary (`US-033`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct E2eeDeviceKeysStatusDto {
    pub device_id: String,
    pub identity_key_version: u32,
    pub signed_prekey_id: u32,
    pub available_one_time_prekeys: u32,
}

/// Deterministic 60-digit Safety Number and QR fingerprint for a peer (`US-033`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyNumberDto {
    pub peer_user_id: String,
    pub peer_display_name: String,
    pub peer_username: String,
    pub numeric_60_digits: String,
    pub fingerprint_hex: String,
    pub trust_status: String,
    pub is_verified: bool,
    pub verified_at_ms: Option<i64>,
}

/// Unacknowledged peer identity key-change warning (`US-033`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct E2eeKeyChangeNoticeDto {
    pub conversation_id: String,
    pub peer_user_id: String,
    pub peer_display_name: String,
    pub peer_username: String,
    pub detected_at_ms: i64,
    pub new_fingerprint_hex: String,
}

/// Complete E2EE and `SFrame` security status for a conversation (`US-033`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct ConversationE2eeStatusDto {
    pub conversation_id: String,
    pub e2ee_enabled: bool,
    pub sframe_enabled: bool,
    pub current_sframe_epoch: u32,
    pub has_unacked_key_change: bool,
    pub has_desynced_sessions: bool,
    pub safety_numbers: Vec<SafetyNumberDto>,
    pub active_key_changes: Vec<E2eeKeyChangeNoticeDto>,
    pub desync_message_ids: Vec<String>,
}

/// Derived `SFrame` symmetric key material for SFU E2EE media calls (`US-033`).
///
/// Implements Zero-PII `Debug` so `key_b64` is never emitted to logs.
#[derive(Clone, PartialEq, Eq)]
pub struct SframeKeyMaterialDto {
    pub room_id: String,
    pub epoch: u32,
    pub key_id: u32,
    pub key_b64: String,
}

impl fmt::Debug for SframeKeyMaterialDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SframeKeyMaterialDto")
            .field("room_id", &self.room_id)
            .field("epoch", &self.epoch)
            .field("key_id", &self.key_id)
            .field("key_b64", &"[REDACTED]")
            .finish()
    }
}

/// Summary returned after ingesting iOS NSE encrypted spool files (`US-033` AC#2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NseSpoolIngestReportDto {
    pub files_scanned: u32,
    pub messages_ingested: u32,
    pub duplicates_skipped: u32,
    pub files_deleted: u32,
}

/// Opt-in Zero-PII Remote Client Telemetry status (`US-043`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TelemetryStatusDto {
    pub opt_in_enabled: bool,
    pub sample_rate_bps: u32,
    pub queued_events: u32,
    pub last_flushed_at_ms: Option<i64>,
}

/// Available Geo-SFU / TURN edge region descriptor (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRegionOptionDto {
    pub region_id: String,
    pub display_name: String,
    pub latency_ms: u32,
    pub is_healthy: bool,
}

/// Result returned when updating or querying preferred Geo-Media region (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRegionStatusDto {
    pub preferred_region: Option<String>,
    pub active_region: String,
    pub failover_applied: bool,
    pub fallback_regions: Vec<String>,
    pub available_regions: Vec<MediaRegionOptionDto>,
}

/// Diagnostics for QUIC/WSS fallback, Mars Smart Heartbeat (`45s..300s`), and Geo-Region (`US-045`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportDiagnosticsDto {
    pub active_transport: String,
    pub is_udp_blocked: bool,
    pub quic_fallback_ms: Option<u64>,
    pub smart_heartbeat_secs: u32,
    pub is_relearning_heartbeat: bool,
    pub active_media_region: String,
    pub preferred_media_region: String,
    pub available_regions: Vec<MediaRegionOptionDto>,
}

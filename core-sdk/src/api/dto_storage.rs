//! Flat Zero-PII FRB v2 DTOs for Client Storage Management (`S-Phase 1`, Sub-Wave 5.1B):
//! 3-tier alerts, storage breakdown, per-conversation usage, consent-gated cleanup plan/result,
//! and storage policy (`ASK_BEFORE_FREE` vs opt-in `AUTO_CLEAN_RECOVERABLE_UNDER_14D`).

/// 3-tier storage warning level derived from device free space, DB headroom, and cache quota.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StorageAlertLevelDto {
    None,
    Info,
    Warning,
    Critical,
}

/// Per-conversation local media cache footprint breakdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationStorageUsageDto {
    pub conversation_id: String,
    pub title: String,
    pub total_bytes: u64,
    pub recoverable_under_14d_bytes: u64,
    pub local_only_over_14d_bytes: u64,
    pub item_count: u64,
}

/// Persisted user storage policy stored in `local_meta`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoragePolicyDto {
    /// `"ASK_BEFORE_FREE"` (default) or `"AUTO_CLEAN_RECOVERABLE_UNDER_14D"`.
    pub cleanup_mode: String,
    /// Soft quota in bytes (`524_288_000` = `500 MiB` default; `0` = unlimited).
    pub media_cache_quota_bytes: u64,
}

/// Complete 100% read-only client storage breakdown snapshot (`STO-05`, `STO-08`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageBreakdownDto {
    pub available_bytes: u64,
    /// `"HOST_NATIVE"`, `"OS_COMMAND"`, or `"FALLBACK"`.
    pub probe_source: String,
    pub alert_level: StorageAlertLevelDto,
    pub sqlite_db_bytes: u64,
    pub sqlite_wal_bytes: u64,
    pub sqlite_shm_bytes: u64,
    pub sqlite_keymeta_bytes: u64,
    pub sqlite_reclaimable_bytes: u64,
    pub images_bytes: u64,
    pub videos_bytes: u64,
    pub audio_bytes: u64,
    pub documents_bytes: u64,
    pub thumbnails_bytes: u64,
    pub orphans_and_temp_bytes: u64,
    pub recoverable_under_14d_bytes: u64,
    pub local_only_over_14d_bytes: u64,
    pub total_app_bytes: u64,
    pub media_cache_quota_bytes: u64,
    pub cleanup_mode: String,
    pub per_conversation: Vec<ConversationStorageUsageDto>,
}

/// Consent-gated storage cleanup plan passed from the confirmation dialog (`STO-01/03`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct StorageCleanupPlanDto {
    pub clean_orphans_and_temp: bool,
    pub clean_recoverable_media_under_14d: bool,
    pub clean_local_only_media_over_14d: bool,
    pub explicit_permanent_loss_ack: bool,
    pub optimize_sqlite_in_place: bool,
    pub conversation_id_filter: Option<String>,
    pub staging_dir_path: Option<String>,
}

/// Detailed byte-reclamation report returned by `execute_storage_cleanup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageCleanupResultDto {
    pub freed_orphans_bytes: u64,
    pub freed_recoverable_media_bytes: u64,
    pub freed_local_only_media_bytes: u64,
    pub sqlite_reclaimed_bytes: u64,
    pub total_freed_bytes: u64,
    pub evicted_entries: u64,
    pub text_messages_preserved: bool,
}

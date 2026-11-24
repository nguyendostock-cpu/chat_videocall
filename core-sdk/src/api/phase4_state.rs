//! Internal Phase 4 runtime state: E2EE device keys & trust store, LAN QR transfer handle,
//! Zero-PII Telemetry collector, Mars Smart Heartbeat, Geo-Region, and Low-Storage counters.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use chrono::Utc;
use tokio::sync::Mutex as AsyncMutex;
use zeroize::Zeroize as _;

use crate::backup_transfer::{EphemeralKeyPair, LanTransferSender, QrPairingPayload};
use crate::e2ee::{
    DeviceKeyStore, GroupSenderKeyStore, IdentityTrustStore, KeyChangeEvent, SecretKey32,
};
use crate::secrets::SecretString;
use crate::storage::{DbConfig, DbConnectionFactory, LOW_DISK_THRESHOLD_BYTES};
use crate::telemetry::{
    TelemetryCollector, TelemetryCollectorConfig, TelemetryPlatform, TelemetryTransportMode,
};
use crate::transport::{
    MARS_INITIAL_PROBE_SECS, SmartHeartbeatConfig, SmartHeartbeatPhase, SmartHeartbeatTracker,
};

use super::dto::{ClientPlatform, CoreInitConfig, NetworkStatus};
use super::dto_phase4::MediaRegionOptionDto;
use super::error::{CoreError, CoreErrorCode};
use super::mappers::to_memory_profile;

/// Default simulated healthy free disk budget (`512 MiB`) until host OS reports real bytes.
pub(super) const DEFAULT_HEALTHY_FREE_BYTES: u64 = 512 * 1024 * 1024;
/// Default active Geo-SFU media region (`US-044`).
pub(super) const DEFAULT_MEDIA_REGION: &str = "ap-southeast";
/// `SecretStore` key persisting the 256-bit local DB master encryption key hex (`US-032`).
pub(super) const KEY_LOCAL_DB_MASTER_HEX: &str = "local_db_master_key_hex";
/// `SecretStore` key persisting the 32-byte iOS NSE App Group spool AEAD key hex (`US-033`).
pub(super) const KEY_IOS_NSE_SPOOL_HEX: &str = "ios_nse_spool_key_hex";

/// Conversation-level E2EE configuration tracked in runtime memory and persisted in `local_meta`.
#[derive(Debug, Clone)]
pub(super) struct ConversationE2eeRuntime {
    pub(super) e2ee_enabled: bool,
    pub(super) sframe_enabled: bool,
    pub(super) sframe_epoch: u32,
    pub(super) key_changes: Vec<KeyChangeEvent>,
    pub(super) desync_message_ids: HashSet<String>,
}

impl Default for ConversationE2eeRuntime {
    fn default() -> Self {
        Self {
            e2ee_enabled: false,
            sframe_enabled: false,
            sframe_epoch: 1,
            key_changes: Vec::new(),
            desync_message_ids: HashSet::new(),
        }
    }
}

/// Active LAN QR sender/receiver state held by `CoreRuntime`.
#[derive(Default)]
pub(super) struct LanTransferRuntime {
    pub(super) sender: Option<Arc<LanTransferSender>>,
    pub(super) active_session_id: Option<String>,
    pub(super) active_qr: Option<QrPairingPayload>,
    pub(super) receiver_keypair: Option<EphemeralKeyPair>,
    pub(super) pending_sas: Option<String>,
}

impl fmt::Debug for LanTransferRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LanTransferRuntime")
            .field("has_sender", &self.sender.is_some())
            .field("active_session_id", &self.active_session_id)
            .finish_non_exhaustive()
    }
}

/// Encapsulates all Phase 4 state attached to `CoreRuntime`.
pub(super) struct Phase4RuntimeState {
    telemetry: TelemetryCollector,
    smart_heartbeat: SmartHeartbeatTracker,
    preferred_region: RwLock<Option<String>>,
    active_region: RwLock<String>,
    active_transport: RwLock<TelemetryTransportMode>,
    quic_fallback_ms: RwLock<Option<u64>>,
    db_key_hex: RwLock<Option<SecretString>>,
    e2ee_device_keys: Mutex<Option<DeviceKeyStore>>,
    e2ee_trust: Mutex<Option<IdentityTrustStore>>,
    e2ee_sender_keys: Mutex<GroupSenderKeyStore>,
    e2ee_conversations: RwLock<HashMap<String, ConversationE2eeRuntime>>,
    lan_transfer: AsyncMutex<LanTransferRuntime>,
    last_available_bytes: AtomicU64,
    last_freed_bytes: AtomicU64,
}

impl fmt::Debug for Phase4RuntimeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Phase4RuntimeState")
            .field("telemetry", &self.telemetry.status())
            .field("active_region", &self.active_region())
            .field("active_transport", &self.active_transport())
            .field("has_db_key", &self.has_db_key())
            .finish_non_exhaustive()
    }
}

impl Phase4RuntimeState {
    #[must_use]
    pub(super) fn new(config: &CoreInitConfig) -> Self {
        let mut telemetry_cfg = TelemetryCollectorConfig::new(
            to_telemetry_platform(config.platform),
            &config.app_version,
        );
        telemetry_cfg.transport_mode = TelemetryTransportMode::Quic;
        DEFAULT_MEDIA_REGION.clone_into(&mut telemetry_cfg.region_hint);
        let initial_key = config.mobile_db_key_hex.clone().map(SecretString::new);

        Self {
            telemetry: TelemetryCollector::new(telemetry_cfg),
            smart_heartbeat: SmartHeartbeatTracker::new(SmartHeartbeatConfig::default(), "default"),
            preferred_region: RwLock::new(None),
            active_region: RwLock::new(DEFAULT_MEDIA_REGION.to_owned()),
            active_transport: RwLock::new(TelemetryTransportMode::Quic),
            quic_fallback_ms: RwLock::new(None),
            db_key_hex: RwLock::new(initial_key),
            e2ee_device_keys: Mutex::new(None),
            e2ee_trust: Mutex::new(None),
            e2ee_sender_keys: Mutex::new(GroupSenderKeyStore::new()),
            e2ee_conversations: RwLock::new(HashMap::new()),
            lan_transfer: AsyncMutex::new(LanTransferRuntime::default()),
            last_available_bytes: AtomicU64::new(DEFAULT_HEALTHY_FREE_BYTES),
            last_freed_bytes: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub(super) const fn telemetry(&self) -> &TelemetryCollector {
        &self.telemetry
    }

    #[must_use]
    pub(super) const fn lan_transfer(&self) -> &AsyncMutex<LanTransferRuntime> {
        &self.lan_transfer
    }

    #[must_use]
    pub(super) fn has_db_key(&self) -> bool {
        self.db_key_hex.read().ok().is_some_and(|g| g.is_some())
    }

    #[must_use]
    pub(super) fn db_key_hex(&self) -> Option<SecretString> {
        self.db_key_hex.read().ok().and_then(|g| g.clone())
    }

    pub(super) fn set_db_key_hex(&self, key: Option<SecretString>) {
        if let Ok(mut guard) = self.db_key_hex.write() {
            *guard = key;
        }
    }

    #[must_use]
    pub(super) fn build_db_factory(&self, config: &CoreInitConfig) -> DbConnectionFactory {
        let db_path = PathBuf::from(&config.db_dir_path).join("chat_core.db");
        let mut db_cfg = DbConfig::new(db_path, to_memory_profile(config.platform));
        if let Some(key) = self.db_key_hex() {
            db_cfg = db_cfg.with_encryption_key_hex(key);
        }
        DbConnectionFactory::new(db_cfg)
    }

    #[must_use]
    pub(super) fn preferred_region(&self) -> Option<String> {
        self.preferred_region.read().ok().and_then(|g| g.clone())
    }

    pub(super) fn set_preferred_region(&self, region: Option<&str>, active: String) {
        if let Ok(mut g) = self.preferred_region.write() {
            *g = region.map(str::to_owned);
        }
        if let Ok(mut g) = self.active_region.write() {
            *g = active;
        }
        self.telemetry.set_region_hint(region);
    }

    #[must_use]
    pub(super) fn active_region(&self) -> String {
        self.active_region
            .read()
            .map_or_else(|_| DEFAULT_MEDIA_REGION.to_owned(), |g| g.clone())
    }

    #[must_use]
    pub(super) fn active_transport(&self) -> TelemetryTransportMode {
        self.active_transport
            .read()
            .map_or(TelemetryTransportMode::Quic, |g| *g)
    }

    #[must_use]
    pub(super) fn quic_fallback_ms(&self) -> Option<u64> {
        self.quic_fallback_ms.read().ok().and_then(|g| *g)
    }

    #[must_use]
    pub(super) fn smart_heartbeat_status(&self) -> (u32, bool) {
        let snap = self.smart_heartbeat.active_snapshot();
        let fallback_secs = u32::try_from(MARS_INITIAL_PROBE_SECS).unwrap_or(45);
        let secs = u32::try_from(snap.current_interval.as_secs()).unwrap_or(fallback_secs);
        let relearning = snap.phase == SmartHeartbeatPhase::SafeRecovery;
        (secs, relearning)
    }

    pub(super) fn on_network_changed(&self, status: NetworkStatus) {
        let now_ms = Utc::now().timestamp_millis();
        let fingerprint = match status {
            NetworkStatus::Online => format!("net-online-{now_ms}"),
            NetworkStatus::Offline => "net-offline".to_owned(),
        };
        let _ = self
            .smart_heartbeat
            .on_network_profile_changed(&fingerprint);
    }

    #[must_use]
    pub(super) fn available_bytes(&self) -> u64 {
        self.last_available_bytes.load(Ordering::Relaxed)
    }

    pub(super) fn set_storage_pressure_stats(&self, available_bytes: u64, freed_bytes: u64) {
        self.last_available_bytes
            .store(available_bytes, Ordering::Relaxed);
        self.last_freed_bytes.store(freed_bytes, Ordering::Relaxed);
    }

    #[must_use]
    pub(super) fn last_freed_bytes(&self) -> u64 {
        self.last_freed_bytes.load(Ordering::Relaxed)
    }

    #[must_use]
    pub(super) fn is_low_storage_active(&self) -> bool {
        self.available_bytes() < LOW_DISK_THRESHOLD_BYTES
    }

    /// Ensures a local `DeviceKeyStore` and `IdentityTrustStore` exist using `OsRng`.
    pub(super) fn ensure_e2ee_initialized(&self, local_user_id: &str) -> Result<(), CoreError> {
        let mut keys_guard = self
            .e2ee_device_keys
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        let store = if let Some(existing) = keys_guard.as_ref() {
            existing
        } else {
            let fresh = DeviceKeyStore::generate("local-device", 20)?;
            *keys_guard = Some(fresh);
            keys_guard
                .as_ref()
                .ok_or_else(|| CoreError::from_code(CoreErrorCode::Internal))?
        };
        let sign_pub = *store.identity().signing_public_bytes();
        let dh_pub = *store.identity().dh_public_bytes();
        drop(keys_guard);

        let mut trust_guard = self
            .e2ee_trust
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        if trust_guard.is_none() {
            *trust_guard = Some(IdentityTrustStore::new(local_user_id, sign_pub, dh_pub));
        }
        Ok(())
    }

    pub(super) fn with_device_keys<R>(
        &self,
        f: impl FnOnce(&mut DeviceKeyStore) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        let mut guard = self
            .e2ee_device_keys
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        let store = guard
            .as_mut()
            .ok_or_else(|| CoreError::from_code(CoreErrorCode::Internal))?;
        f(store)
    }

    pub(super) fn with_trust_store<R>(
        &self,
        f: impl FnOnce(&mut IdentityTrustStore) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        let mut guard = self
            .e2ee_trust
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        let store = guard
            .as_mut()
            .ok_or_else(|| CoreError::from_code(CoreErrorCode::Internal))?;
        f(store)
    }

    pub(super) fn with_sender_keys<R>(
        &self,
        f: impl FnOnce(&mut GroupSenderKeyStore) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        let mut guard = self
            .e2ee_sender_keys
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        f(&mut guard)
    }

    pub(super) fn get_conv_e2ee(&self, conv_id: &str) -> ConversationE2eeRuntime {
        self.e2ee_conversations
            .read()
            .ok()
            .and_then(|g| g.get(conv_id).cloned())
            .unwrap_or_default()
    }

    pub(super) fn update_conv_e2ee(
        &self,
        conv_id: &str,
        f: impl FnOnce(&mut ConversationE2eeRuntime),
    ) -> ConversationE2eeRuntime {
        if let Ok(mut guard) = self.e2ee_conversations.write() {
            let entry = guard.entry(conv_id.to_owned()).or_default();
            f(entry);
            return entry.clone();
        }
        ConversationE2eeRuntime::default()
    }
}

#[must_use]
pub(super) const fn to_telemetry_platform(platform: ClientPlatform) -> TelemetryPlatform {
    match platform {
        ClientPlatform::Windows => TelemetryPlatform::Windows,
        ClientPlatform::Macos => TelemetryPlatform::Macos,
        ClientPlatform::Linux => TelemetryPlatform::Linux,
        ClientPlatform::Android => TelemetryPlatform::Android,
        ClientPlatform::Ios => TelemetryPlatform::Ios,
    }
}

#[must_use]
pub(super) fn default_media_regions() -> Vec<MediaRegionOptionDto> {
    vec![
        MediaRegionOptionDto {
            region_id: "ap-southeast".to_owned(),
            display_name: "Singapore (AP-Southeast)".to_owned(),
            latency_ms: 28,
            is_healthy: true,
        },
        MediaRegionOptionDto {
            region_id: "eu-west".to_owned(),
            display_name: "Frankfurt (EU-West)".to_owned(),
            latency_ms: 145,
            is_healthy: true,
        },
        MediaRegionOptionDto {
            region_id: "us-east".to_owned(),
            display_name: "Virginia (US-East)".to_owned(),
            latency_ms: 210,
            is_healthy: true,
        },
    ]
}

/// Strictly parses a 64-character hexadecimal string into a 32-byte [`SecretKey32`],
/// zeroizing intermediate buffers (`SEC-G4-M01`).
pub(super) fn parse_hex_secret_key32(raw: &str) -> Result<SecretKey32, CoreError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let mut bytes =
        hex::decode(trimmed).map_err(|_| CoreError::invalid_input("error.common.invalid_input"))?;
    let mut arr = [0_u8; 32];
    if bytes.len() != 32 {
        bytes.zeroize();
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    arr.copy_from_slice(&bytes);
    bytes.zeroize();
    let key = SecretKey32::from_bytes(arr);
    arr.zeroize();
    Ok(key)
}

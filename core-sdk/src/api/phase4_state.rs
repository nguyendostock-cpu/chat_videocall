//! Internal Phase 4 runtime state: E2EE sub-state, LAN QR transfer handle,
//! Zero-PII Telemetry collector, Mars Smart Heartbeat, Geo-Region, and Low-Storage counters.

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use chrono::Utc;
use tokio::sync::Mutex as AsyncMutex;

use crate::backup_transfer::{EphemeralKeyPair, LanTransferSender, QrPairingPayload};
use crate::e2ee::{
    DeviceKeyStore, DoubleRatchetSession, E2eeCipherEnvelope, GroupSenderKeyStore,
    IdentityTrustStore, KeyChangeEvent, MessageDecryptOutcome,
};
use crate::secrets::SecretString;
use crate::storage::{DbConfig, DbConnectionFactory};
use crate::telemetry::{
    TelemetryCollector, TelemetryCollectorConfig, TelemetryPlatform, TelemetryTransportMode,
};
use crate::transport::{
    MARS_INITIAL_PROBE_SECS, SmartHeartbeatConfig, SmartHeartbeatPhase, SmartHeartbeatTracker,
};

use super::dto::{ClientPlatform, CoreInitConfig, NetworkStatus};
use super::error::CoreError;
use super::mappers::to_memory_profile;
use super::phase4_disk_probe::DiskSpaceProbe;
use super::phase4_e2ee_state::{ConversationE2eeRuntime, DrSessionKey, E2eeRuntimeState};
use super::phase4_transport_bridge::initial_transport_mode;

/// Fallback healthy free disk budget (`512 MiB`) only when OS disk probing is unavailable.
pub(super) const DEFAULT_HEALTHY_FREE_BYTES: u64 = 512 * 1024 * 1024;
/// Default active Geo-SFU media region (`US-044`).
pub(super) const DEFAULT_MEDIA_REGION: &str = "ap-southeast";
/// `SecretStore` key persisting the 256-bit local DB master encryption key hex (`US-032`).
pub(super) const KEY_LOCAL_DB_MASTER_HEX: &str = "local_db_master_key_hex";
/// `SecretStore` key persisting the 32-byte iOS NSE App Group spool AEAD key hex (`US-033`).
pub(super) const KEY_IOS_NSE_SPOOL_HEX: &str = "ios_nse_spool_key_hex";

/// Active LAN QR sender/receiver state held by `CoreRuntime`.
#[derive(Default)]
pub(super) struct LanTransferRuntime {
    pub(super) sender: Option<Arc<LanTransferSender>>,
    pub(super) active_session_id: Option<String>,
    pub(super) active_qr: Option<QrPairingPayload>,
    pub(super) receiver_keypair: Option<EphemeralKeyPair>,
    pub(super) pending_sas: Option<String>,
    pub(super) sender_done_chunks: u32,
    pub(super) sender_completed: bool,
}

impl fmt::Debug for LanTransferRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LanTransferRuntime")
            .field("has_sender", &self.sender.is_some())
            .field("active_session_id", &self.active_session_id)
            .field("sender_done_chunks", &self.sender_done_chunks)
            .field("sender_completed", &self.sender_completed)
            .finish_non_exhaustive()
    }
}

/// Encapsulates all Phase 4 state attached to `CoreRuntime`.
pub(super) struct Phase4RuntimeState {
    telemetry: TelemetryCollector,
    smart_heartbeat: Arc<SmartHeartbeatTracker>,
    preferred_region: RwLock<Option<String>>,
    active_region: RwLock<String>,
    region_failover_applied: AtomicBool,
    active_transport: RwLock<TelemetryTransportMode>,
    quic_fallback_ms: RwLock<Option<u64>>,
    db_key_hex: RwLock<Option<SecretString>>,
    e2ee: E2eeRuntimeState,
    lan_transfer: AsyncMutex<LanTransferRuntime>,
    disk_probe: DiskSpaceProbe,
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
        let initial_mode = initial_transport_mode();
        let mut telemetry_cfg = TelemetryCollectorConfig::new(
            to_telemetry_platform(config.platform),
            &config.app_version,
        );
        telemetry_cfg.transport_mode = initial_mode;
        DEFAULT_MEDIA_REGION.clone_into(&mut telemetry_cfg.region_hint);
        let initial_key = config.mobile_db_key_hex.clone().map(SecretString::new);

        Self {
            telemetry: TelemetryCollector::new(telemetry_cfg),
            smart_heartbeat: Arc::new(SmartHeartbeatTracker::new(
                SmartHeartbeatConfig::default(),
                "default",
            )),
            preferred_region: RwLock::new(None),
            active_region: RwLock::new(DEFAULT_MEDIA_REGION.to_owned()),
            region_failover_applied: AtomicBool::new(false),
            active_transport: RwLock::new(initial_mode),
            quic_fallback_ms: RwLock::new(None),
            db_key_hex: RwLock::new(initial_key),
            e2ee: E2eeRuntimeState::new(),
            lan_transfer: AsyncMutex::new(LanTransferRuntime::default()),
            disk_probe: DiskSpaceProbe::new(),
            last_available_bytes: AtomicU64::new(DEFAULT_HEALTHY_FREE_BYTES),
            last_freed_bytes: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub(super) const fn telemetry(&self) -> &TelemetryCollector {
        &self.telemetry
    }

    #[must_use]
    pub(super) fn smart_heartbeat(&self) -> Arc<SmartHeartbeatTracker> {
        Arc::clone(&self.smart_heartbeat)
    }

    #[must_use]
    pub(super) const fn lan_transfer(&self) -> &AsyncMutex<LanTransferRuntime> {
        &self.lan_transfer
    }

    #[must_use]
    pub(super) const fn disk_probe(&self) -> &DiskSpaceProbe {
        &self.disk_probe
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
        self.region_failover_applied.store(false, Ordering::Relaxed);
        self.telemetry.set_region_hint(region);
    }

    pub(super) fn record_active_media_region(&self, active: String, failover_applied: bool) {
        if let Ok(mut g) = self.active_region.write() {
            *g = active;
        }
        self.region_failover_applied
            .store(failover_applied, Ordering::Relaxed);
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
            .map_or_else(|_| initial_transport_mode(), |g| *g)
    }

    #[must_use]
    pub(super) fn quic_fallback_ms(&self) -> Option<u64> {
        self.quic_fallback_ms.read().ok().and_then(|g| *g)
    }

    pub(super) fn set_transport_diagnostics(
        &self,
        mode: TelemetryTransportMode,
        fallback_ms: Option<u64>,
    ) {
        if let Ok(mut g) = self.active_transport.write() {
            *g = mode;
        }
        if let Ok(mut g) = self.quic_fallback_ms.write() {
            *g = fallback_ms;
        }
        self.telemetry.set_transport_mode(mode);
    }

    #[must_use]
    pub(super) fn smart_heartbeat_status(&self) -> (u32, bool) {
        let snap = self.smart_heartbeat.active_snapshot();
        let fallback_secs = u32::try_from(MARS_INITIAL_PROBE_SECS).unwrap_or(45);
        let secs = u32::try_from(snap.current_interval.as_secs()).unwrap_or(fallback_secs);
        (secs, snap.phase == SmartHeartbeatPhase::SafeRecovery)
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
    pub(super) fn has_matching_e2ee_identity(&self, user_id: &str, device_id: &str) -> bool {
        self.e2ee.has_matching_identity(user_id, device_id)
    }

    pub(super) fn install_e2ee_device_keys(
        &self,
        user_id: &str,
        store: DeviceKeyStore,
    ) -> Result<(), CoreError> {
        self.e2ee.install_device_keys(user_id, store)
    }

    pub(super) fn with_device_keys<R>(
        &self,
        f: impl FnOnce(&mut DeviceKeyStore) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        self.e2ee.with_device_keys(f)
    }

    pub(super) fn with_trust_store<R>(
        &self,
        f: impl FnOnce(&mut IdentityTrustStore) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        self.e2ee.with_trust_store(f)
    }

    pub(super) fn with_sender_keys<R>(
        &self,
        f: impl FnOnce(&mut GroupSenderKeyStore) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        self.e2ee.with_sender_keys(f)
    }

    pub(super) fn store_dr_session(&self, key: DrSessionKey, session: DoubleRatchetSession) {
        self.e2ee.store_dr_session(key, session);
    }

    pub(super) fn decrypt_with_dr_session(
        &self,
        key: &DrSessionKey,
        envelope: &E2eeCipherEnvelope,
    ) -> MessageDecryptOutcome {
        self.e2ee.decrypt_with_dr_session(key, envelope)
    }

    pub(super) fn get_conv_e2ee(&self, conv_id: &str) -> ConversationE2eeRuntime {
        self.e2ee.get_conv(conv_id)
    }

    pub(super) fn update_conv_e2ee(
        &self,
        conv_id: &str,
        f: impl FnOnce(&mut ConversationE2eeRuntime),
    ) -> ConversationE2eeRuntime {
        self.e2ee.update_conv(conv_id, f)
    }

    pub(super) fn record_conv_key_change(&self, conv_id: &str, kc: KeyChangeEvent) {
        self.e2ee.record_key_change(conv_id, kc);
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

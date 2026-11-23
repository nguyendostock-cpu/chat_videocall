//! Global singleton `CoreRuntime` wiring `storage`, `secrets`, `transport`, `sync`, and `media`.

use std::fmt;
use std::sync::{Arc, OnceLock, RwLock};

use tokio::sync::{RwLock as AsyncRwLock, watch};
use tracing::{info, warn};

use crate::media::MediaTransferService;
use crate::secrets::{
    KEY_REFRESH_TOKEN, MobileCallbackSecretStore, SecretBackendKind, SecretStore, SecretString,
};
use crate::storage::LocalStorage;
use crate::sync::{OutboxDispatcher, WatermarkSyncEngine};
use crate::transport::{AdaptiveHeartbeatTracker, AsyncReadAckBatcher, HttpClient, WsClientHandle};

use super::call_state::CallRuntimeState;
use super::dto::{AppLifecyclePhase, ConnectionStateDto, CoreEvent, CoreInitConfig, NetworkStatus};
use super::error::{CoreError, CoreErrorCode};
pub(super) use super::event_bridge::{publish_event, subscribe_event_bus};
use super::runtime_bootstrap::{
    build_and_start_runtime, open_storage_blocking, validate_init_config,
};
use super::ws_connector::{
    WsSupervisorState, notify_lifecycle_foreground, notify_network_online,
    spawn_connect_ws_if_ready, spawn_outbox_drain,
};

pub(super) const META_CURRENT_USER_ID: &str = "current_user_id";
pub(super) const META_DEVICE_ID: &str = "device_id";

static RUNTIME_SLOT: OnceLock<RwLock<Option<Arc<CoreRuntime>>>> = OnceLock::new();

pub(super) struct CoreRuntimeParts {
    pub(super) config: CoreInitConfig,
    pub(super) storage: LocalStorage,
    pub(super) secret_store: Arc<dyn SecretStore>,
    pub(super) mobile_secrets: Option<Arc<MobileCallbackSecretStore>>,
    pub(super) http: HttpClient,
    pub(super) outbox: OutboxDispatcher,
    pub(super) sync: WatermarkSyncEngine,
    pub(super) media: MediaTransferService,
    pub(super) ack_batcher: AsyncReadAckBatcher,
    pub(super) call_state: CallRuntimeState,
    pub(super) heartbeat_tracker: Arc<AdaptiveHeartbeatTracker>,
    pub(super) ws: AsyncRwLock<Option<WsClientHandle>>,
    pub(super) ws_supervisor: WsSupervisorState,
    pub(super) lifecycle: RwLock<AppLifecyclePhase>,
    pub(super) network: RwLock<NetworkStatus>,
    pub(super) current_user_id: RwLock<Option<String>>,
    pub(super) shutdown_tx: watch::Sender<bool>,
}

/// Active `core-sdk` runtime holding storage, transport, sync, media, and secret handles.
pub(super) struct CoreRuntime {
    config: CoreInitConfig,
    storage: LocalStorage,
    secret_store: Arc<dyn SecretStore>,
    mobile_secrets: Option<Arc<MobileCallbackSecretStore>>,
    http: HttpClient,
    outbox: OutboxDispatcher,
    sync: WatermarkSyncEngine,
    media: MediaTransferService,
    ack_batcher: AsyncReadAckBatcher,
    call_state: CallRuntimeState,
    heartbeat_tracker: Arc<AdaptiveHeartbeatTracker>,
    ws: AsyncRwLock<Option<WsClientHandle>>,
    ws_supervisor: WsSupervisorState,
    lifecycle: RwLock<AppLifecyclePhase>,
    network: RwLock<NetworkStatus>,
    current_user_id: RwLock<Option<String>>,
    shutdown_tx: watch::Sender<bool>,
}

impl fmt::Debug for CoreRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreRuntime")
            .field("platform", &self.config.platform)
            .field("app_version", &self.config.app_version)
            .field("secret_backend", &self.secret_store.backend_kind())
            .finish_non_exhaustive()
    }
}

impl CoreRuntime {
    pub(super) fn from_parts(parts: CoreRuntimeParts) -> Self {
        Self {
            config: parts.config,
            storage: parts.storage,
            secret_store: parts.secret_store,
            mobile_secrets: parts.mobile_secrets,
            http: parts.http,
            outbox: parts.outbox,
            sync: parts.sync,
            media: parts.media,
            ack_batcher: parts.ack_batcher,
            call_state: parts.call_state,
            heartbeat_tracker: parts.heartbeat_tracker,
            ws: parts.ws,
            ws_supervisor: parts.ws_supervisor,
            lifecycle: parts.lifecycle,
            network: parts.network,
            current_user_id: parts.current_user_id,
            shutdown_tx: parts.shutdown_tx,
        }
    }

    #[must_use]
    pub(super) const fn config(&self) -> &CoreInitConfig {
        &self.config
    }

    #[must_use]
    pub(super) const fn storage(&self) -> &LocalStorage {
        &self.storage
    }

    #[must_use]
    pub(super) const fn http(&self) -> &HttpClient {
        &self.http
    }

    #[must_use]
    pub(super) const fn outbox(&self) -> &OutboxDispatcher {
        &self.outbox
    }

    #[must_use]
    pub(super) const fn sync(&self) -> &WatermarkSyncEngine {
        &self.sync
    }

    #[must_use]
    pub(super) const fn media(&self) -> &MediaTransferService {
        &self.media
    }

    #[must_use]
    pub(super) const fn ack_batcher(&self) -> &AsyncReadAckBatcher {
        &self.ack_batcher
    }

    #[must_use]
    pub(super) const fn call_state(&self) -> &CallRuntimeState {
        &self.call_state
    }

    #[must_use]
    pub(super) fn heartbeat_tracker(&self) -> Arc<AdaptiveHeartbeatTracker> {
        Arc::clone(&self.heartbeat_tracker)
    }

    #[must_use]
    pub(super) const fn ws_supervisor(&self) -> &WsSupervisorState {
        &self.ws_supervisor
    }

    #[must_use]
    pub(super) fn secret_backend_kind(&self) -> SecretBackendKind {
        self.secret_store.backend_kind()
    }

    pub(super) fn has_refresh_token(&self) -> Result<bool, CoreError> {
        let token = self.secret_store.get_secret(KEY_REFRESH_TOKEN)?;
        Ok(token.is_some_and(|s| !s.expose().trim().is_empty()))
    }

    #[must_use]
    pub(super) fn current_user_id(&self) -> Option<String> {
        self.current_user_id.read().ok().and_then(|g| g.clone())
    }

    pub(super) fn set_current_user_id(&self, user_id: Option<String>) {
        if let Ok(mut guard) = self.current_user_id.write() {
            *guard = user_id;
        }
    }

    #[must_use]
    pub(super) fn lifecycle_phase(&self) -> AppLifecyclePhase {
        self.lifecycle
            .read()
            .map_or(AppLifecyclePhase::Foreground, |g| *g)
    }

    pub(super) fn set_lifecycle_phase(&self, phase: AppLifecyclePhase) {
        if let Ok(mut guard) = self.lifecycle.write() {
            *guard = phase;
        }
    }

    #[must_use]
    pub(super) fn network_status(&self) -> NetworkStatus {
        self.network.read().map_or(NetworkStatus::Online, |g| *g)
    }

    pub(super) fn set_network_status(&self, status: NetworkStatus) {
        if let Ok(mut guard) = self.network.write() {
            *guard = status;
        }
    }

    pub(super) fn hydrate_mobile_refresh_token(
        &self,
        refresh_token: Option<String>,
    ) -> Result<(), CoreError> {
        let secret = refresh_token.map(SecretString::new);
        if let Some(ref mobile) = self.mobile_secrets {
            mobile.hydrate_from_host(KEY_REFRESH_TOKEN, secret)?;
            return Ok(());
        }
        match secret {
            Some(tok) => self.secret_store.set_secret(KEY_REFRESH_TOKEN, &tok)?,
            None => self.secret_store.delete_secret(KEY_REFRESH_TOKEN)?,
        }
        Ok(())
    }

    pub(super) async fn read_non_empty_meta(&self, key: &str) -> Result<Option<String>, CoreError> {
        read_non_empty_meta(&self.storage, key).await
    }

    pub(super) async fn persist_session_identity(
        &self,
        user_id: &str,
        device_id: &str,
    ) -> Result<(), CoreError> {
        self.set_current_user_id(Some(user_id.to_owned()));
        self.storage
            .writer()
            .set_local_meta(META_CURRENT_USER_ID, user_id)
            .await?;
        self.storage
            .writer()
            .set_local_meta(META_DEVICE_ID, device_id)
            .await?;
        Ok(())
    }

    /// Clears local authenticated session state across RAM, `SecretStore`, and `local_meta`.
    pub(super) async fn clear_session_identity(&self) {
        self.set_current_user_id(None);
        self.call_state.reset_all();
        self.http.clear_local_session();
        if let Err(err) = self
            .storage
            .writer()
            .delete_local_meta(META_CURRENT_USER_ID)
            .await
        {
            warn!(
                target: "core_sdk::api::runtime",
                error = %err,
                "failed to delete current_user_id from local_meta"
            );
        }
    }

    pub(super) async fn current_ws(&self) -> Option<WsClientHandle> {
        self.ws.read().await.clone()
    }

    pub(super) async fn set_ws(&self, handle: WsClientHandle) {
        let mut guard = self.ws.write().await;
        *guard = Some(handle);
    }

    pub(super) async fn clear_ws(&self) {
        let existing = {
            let mut guard = self.ws.write().await;
            guard.take()
        };
        if let Some(handle) = existing {
            handle.close().await;
        }
    }

    pub(super) fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    pub(super) fn spawn_outbox_drain(self: &Arc<Self>) {
        spawn_outbox_drain(self);
    }

    pub(super) fn spawn_connect_ws_if_ready(self: &Arc<Self>) {
        spawn_connect_ws_if_ready(self);
    }

    pub(super) fn notify_network_online(self: &Arc<Self>) {
        notify_network_online(self);
    }

    pub(super) fn notify_lifecycle_foreground(self: &Arc<Self>) {
        notify_lifecycle_foreground(self);
    }

    pub(super) fn wake_ws_supervisor(&self) {
        self.ws_supervisor.wake();
    }

    async fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        self.ws_supervisor.wake();
        let _ = self.ack_batcher.flush_now().await;
        self.clear_ws().await;
        if let Err(err) = self.storage.writer().shutdown().await {
            warn!(
                target: "core_sdk::api::runtime",
                error = %err,
                "failed to cleanly stop SQLite writer thread"
            );
        }
    }
}

/// Reads a `local_meta` entry, treating whitespace-only strings as absent (`BLK-G3-02`).
pub(super) async fn read_non_empty_meta(
    storage: &LocalStorage,
    key: &str,
) -> Result<Option<String>, CoreError> {
    let raw = storage.reader().get_local_meta(key).await?;
    Ok(raw.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()))
}

/// Returns a cloned handle to the active [`CoreRuntime`], or [`CoreError::not_initialized`].
pub(super) fn get_runtime() -> Result<Arc<CoreRuntime>, CoreError> {
    let slot = runtime_slot();
    let guard = slot
        .read()
        .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
    guard.clone().ok_or_else(CoreError::not_initialized)
}

/// Initializes (or re-initializes) the singleton [`CoreRuntime`] from `config`.
pub(super) async fn init_runtime(config: CoreInitConfig) -> Result<(), CoreError> {
    init_runtime_internal(config, false).await
}

#[cfg(test)]
pub(super) async fn init_runtime_with_volatile_secrets(
    config: CoreInitConfig,
) -> Result<(), CoreError> {
    init_runtime_internal(config, true).await
}

async fn init_runtime_internal(
    config: CoreInitConfig,
    force_volatile_desktop_secrets: bool,
) -> Result<(), CoreError> {
    validate_init_config(&config)?;
    let storage = open_storage_blocking(&config).await?;
    let runtime = build_and_start_runtime(config, storage, force_volatile_desktop_secrets).await?;

    let previous = swap_runtime(Some(Arc::clone(&runtime)))?;
    if let Some(old_rt) = previous {
        old_rt.shutdown().await;
    }

    info!(
        target: "core_sdk::api::runtime",
        platform = runtime.config().platform.as_wire_str(),
        app_version = %runtime.config().app_version,
        "core-sdk runtime initialized"
    );
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Offline,
    });
    Ok(())
}

/// Gracefully shuts down the active [`CoreRuntime`] and flushes `SQLite` WAL.
pub(super) async fn shutdown_runtime() -> Result<(), CoreError> {
    let previous = swap_runtime(None)?;
    if let Some(rt) = previous {
        rt.shutdown().await;
    }
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Offline,
    });
    Ok(())
}

fn runtime_slot() -> &'static RwLock<Option<Arc<CoreRuntime>>> {
    RUNTIME_SLOT.get_or_init(|| RwLock::new(None))
}

fn swap_runtime(next: Option<Arc<CoreRuntime>>) -> Result<Option<Arc<CoreRuntime>>, CoreError> {
    let mut guard = runtime_slot()
        .write()
        .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
    Ok(std::mem::replace(&mut *guard, next))
}

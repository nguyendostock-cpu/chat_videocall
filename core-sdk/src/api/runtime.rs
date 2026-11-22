//! Global singleton `CoreRuntime` wiring `storage`, `secrets`, `transport`, `sync`, and `media`.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use chat_proto::v1 as proto;
use tokio::sync::{RwLock as AsyncRwLock, mpsc, watch};
use tracing::{info, warn};

use crate::media::MediaTransferService;
use crate::secrets::{
    DEFAULT_SECRET_SERVICE, KEY_REFRESH_TOKEN, KeyringSecretStore, MobileCallbackSecretStore,
    SecretBackendKind, SecretStore, SecretString,
};
use crate::storage::{DbConfig, DbConnectionFactory, LocalStorage};
use crate::sync::{OutboxDispatcher, WatermarkSyncEngine};
use crate::transport::{
    AsyncReadAckBatcher, BackoffConfig, DEFAULT_BATCH_WINDOW_MS, HttpClient, HttpClientConfig,
    SdkEvent, WsClientHandle,
};

use super::dto::{AppLifecyclePhase, ConnectionStateDto, CoreEvent, CoreInitConfig, NetworkStatus};
use super::error::{CoreError, CoreErrorCode};
pub(super) use super::event_bridge::{publish_event, subscribe_event_bus};
use super::event_bridge::{run_read_ack_sender, run_sdk_event_bridge};
use super::mappers::to_memory_profile;
use super::ws_connector::{spawn_connect_ws_if_ready, spawn_outbox_drain};

const SDK_EVENT_CHANNEL_CAPACITY: usize = 256;
const READ_ACK_CHANNEL_CAPACITY: usize = 64;
const META_CURRENT_USER_ID: &str = "current_user_id";
const META_DEVICE_ID: &str = "device_id";

static RUNTIME_SLOT: OnceLock<RwLock<Option<Arc<CoreRuntime>>>> = OnceLock::new();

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
    ws: AsyncRwLock<Option<WsClientHandle>>,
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
    pub(super) fn secret_backend_kind(&self) -> SecretBackendKind {
        self.secret_store.backend_kind()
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

    async fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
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
    validate_init_config(&config)?;
    let storage = open_storage_blocking(&config).await?;
    let runtime = build_and_start_runtime(config, storage).await?;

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

async fn build_and_start_runtime(
    config: CoreInitConfig,
    storage: LocalStorage,
) -> Result<Arc<CoreRuntime>, CoreError> {
    let (secret_store, mobile_secrets) = build_secret_store(&config);
    let http = HttpClient::new(
        &HttpClientConfig::new(&config.server_base_url),
        Arc::clone(&secret_store),
    )?;
    let restored_user = storage
        .reader()
        .get_local_meta(META_CURRENT_USER_ID)
        .await?;
    if let Some(device_id) = storage.reader().get_local_meta(META_DEVICE_ID).await? {
        http.set_session_credentials(None, Some(device_id));
    }
    let (sdk_tx, sdk_rx) = mpsc::channel::<SdkEvent>(SDK_EVENT_CHANNEL_CAPACITY);
    let (ack_tx, ack_rx) = mpsc::channel::<proto::BatchReadAck>(READ_ACK_CHANNEL_CAPACITY);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let outbox = OutboxDispatcher::new(
        storage.clone(),
        BackoffConfig::default(),
        Some(sdk_tx.clone()),
    );
    let sync = WatermarkSyncEngine::new(storage.clone(), Some(sdk_tx.clone()));
    let media = MediaTransferService::new(
        http.clone(),
        storage.clone(),
        &config.media_cache_dir_path,
        Some(sdk_tx),
    )?;
    let ack_batcher =
        AsyncReadAckBatcher::spawn(Duration::from_millis(DEFAULT_BATCH_WINDOW_MS), ack_tx);
    let runtime = Arc::new(CoreRuntime {
        config,
        storage: storage.clone(),
        secret_store,
        mobile_secrets,
        http,
        outbox,
        sync,
        media,
        ack_batcher,
        ws: AsyncRwLock::new(None),
        lifecycle: RwLock::new(AppLifecyclePhase::Foreground),
        network: RwLock::new(NetworkStatus::Online),
        current_user_id: RwLock::new(restored_user),
        shutdown_tx,
    });
    tokio::spawn(run_sdk_event_bridge(storage, sdk_rx, shutdown_rx.clone()));
    tokio::spawn(run_read_ack_sender(
        Arc::clone(&runtime),
        ack_rx,
        shutdown_rx,
    ));
    Ok(runtime)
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

fn validate_init_config(config: &CoreInitConfig) -> Result<(), CoreError> {
    let empty_field = config.db_dir_path.trim().is_empty()
        || config.media_cache_dir_path.trim().is_empty()
        || config.server_base_url.trim().is_empty()
        || config.ws_url.trim().is_empty()
        || config.app_version.trim().is_empty()
        || config.device_name.trim().is_empty();
    if empty_field {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    Ok(())
}

async fn open_storage_blocking(config: &CoreInitConfig) -> Result<LocalStorage, CoreError> {
    let db_path = PathBuf::from(&config.db_dir_path).join("chat_core.db");
    let profile = to_memory_profile(config.platform);
    let mut db_cfg = DbConfig::new(db_path, profile);
    if let Some(ref key_hex) = config.mobile_db_key_hex {
        db_cfg = db_cfg.with_encryption_key_hex(SecretString::new(key_hex.clone()));
    }
    let storage =
        tokio::task::spawn_blocking(move || DbConnectionFactory::new(db_cfg).open_storage())
            .await
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))??;
    Ok(storage)
}

fn build_secret_store(
    config: &CoreInitConfig,
) -> (Arc<dyn SecretStore>, Option<Arc<MobileCallbackSecretStore>>) {
    if config.platform.is_mobile() {
        let mobile = Arc::new(MobileCallbackSecretStore::new(Arc::new(|key, value| {
            if key == KEY_REFRESH_TOKEN {
                publish_event(CoreEvent::SecretStoreSaveRequested {
                    refresh_token: value.map(|s| s.expose().to_owned()),
                });
            }
        })));
        let store: Arc<dyn SecretStore> = mobile.clone();
        (store, Some(mobile))
    } else {
        let desktop = Arc::new(KeyringSecretStore::new(DEFAULT_SECRET_SERVICE));
        (desktop, None)
    }
}

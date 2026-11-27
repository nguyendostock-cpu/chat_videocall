//! Global runtime slot, storage opening, secret store construction, and bootstrap lifecycle
//! for `CoreRuntime`.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use tokio::sync::{RwLock as AsyncRwLock, mpsc, watch};
use tracing::info;

use chat_proto::v1 as proto;

use crate::media::MediaTransferService;
use crate::secrets::{
    DEFAULT_SECRET_SERVICE, KEY_REFRESH_TOKEN, KeyringSecretStore, MobileCallbackSecretStore,
    SecretStore, SecretString,
};
use crate::storage::{DbConfig, DbConnectionFactory, LocalStorage};
use crate::sync::{OutboxDispatcher, WatermarkSyncEngine};
use crate::transport::{
    ADAPTIVE_FOREGROUND_DEFAULT_SECS, ADAPTIVE_MIN_STEP_DOWN_SECS, AdaptiveHeartbeatTracker,
    AsyncReadAckBatcher, BackoffConfig, DEFAULT_BATCH_WINDOW_MS, HttpClient, HttpClientConfig,
    SdkEvent,
};

use super::call_state::CallRuntimeState;
use super::dto::{AppLifecyclePhase, ConnectionStateDto, CoreEvent, CoreInitConfig, NetworkStatus};
use super::error::{CoreError, CoreErrorCode};
use super::event_bridge::{publish_event, run_read_ack_sender, run_sdk_event_bridge};
use super::mappers::to_memory_profile;
use super::phase4_e2ee_bridge::CoreE2eeSyncBridge;
use super::phase4_state::Phase4RuntimeState;
use super::runtime::{CoreRuntime, CoreRuntimeParts, META_CURRENT_USER_ID, META_DEVICE_ID};
use super::ws_connector::WsSupervisorState;

const SDK_EVENT_CHANNEL_CAPACITY: usize = 256;
const READ_ACK_CHANNEL_CAPACITY: usize = 64;

static RUNTIME_SLOT: OnceLock<RwLock<Option<Arc<CoreRuntime>>>> = OnceLock::new();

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

/// Gracefully shuts down the active [`CoreRuntime`] and flushes `SQLite` WAL.
pub(super) async fn shutdown_runtime() -> Result<(), CoreError> {
    super::runtime_wipe::clear_remembered_staging_dir();
    let previous = swap_runtime(None)?;
    if let Some(rt) = previous {
        rt.shutdown().await;
    }
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Offline,
    });
    Ok(())
}

/// Closes the active runtime cleanly (releasing Windows `SQLite` file locks), migrates/opens
/// the database with `key_hex` under `chat_chacha20_vfs`, and restores the runtime in place.
pub(super) async fn reopen_runtime_with_encryption_key(key_hex: String) -> Result<bool, CoreError> {
    let (old_config, phase4, force_volatile, was_plaintext) = {
        let current = get_runtime()?;
        let cfg = current.config().clone();
        let db_path = PathBuf::from(&cfg.db_dir_path).join("chat_core.db");
        let plaintext = DbConnectionFactory::is_plaintext_sqlite_header(&db_path).unwrap_or(false);
        let volatile = current.secret_backend_kind()
            == crate::secrets::SecretBackendKind::VolatileMemoryFallback;
        (cfg, current.phase4_arc(), volatile, plaintext)
    };

    let mut next_config = old_config.clone();
    next_config.mobile_db_key_hex = Some(key_hex.clone());

    if let Some(old_rt) = swap_runtime(None)? {
        let weak_old = Arc::downgrade(&old_rt);
        old_rt.shutdown().await;
        drop(old_rt);
        for _ in 0..50 {
            if weak_old.strong_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    match open_storage_blocking(&next_config).await {
        Ok(storage) => {
            phase4.set_db_key_hex(Some(SecretString::new(key_hex)));
            let runtime =
                build_and_start_runtime_with_phase4(next_config, storage, force_volatile, phase4)
                    .await?;
            let _ = swap_runtime(Some(runtime))?;
            Ok(was_plaintext)
        }
        Err(err) => {
            if let Ok(rollback_storage) = open_storage_blocking(&old_config).await
                && let Ok(restored) = build_and_start_runtime_with_phase4(
                    old_config,
                    rollback_storage,
                    force_volatile,
                    phase4,
                )
                .await
            {
                let _ = swap_runtime(Some(restored));
            }
            Err(err)
        }
    }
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

pub(super) async fn open_storage_blocking(
    config: &CoreInitConfig,
) -> Result<LocalStorage, CoreError> {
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

pub(super) async fn build_and_start_runtime(
    config: CoreInitConfig,
    storage: LocalStorage,
    force_volatile_desktop_secrets: bool,
) -> Result<Arc<CoreRuntime>, CoreError> {
    let phase4 = Arc::new(Phase4RuntimeState::new(&config));
    build_and_start_runtime_with_phase4(config, storage, force_volatile_desktop_secrets, phase4)
        .await
}

async fn build_and_start_runtime_with_phase4(
    config: CoreInitConfig,
    storage: LocalStorage,
    force_volatile_desktop_secrets: bool,
    phase4: Arc<Phase4RuntimeState>,
) -> Result<Arc<CoreRuntime>, CoreError> {
    let (secret_store, mobile_secrets) =
        build_secret_store(&config, force_volatile_desktop_secrets);
    let http = HttpClient::new(
        &HttpClientConfig::new(&config.server_base_url),
        Arc::clone(&secret_store),
    )?;
    let restored_user = restore_session_and_heal_previews(&storage, &http).await?;
    let current_user_id = Arc::new(RwLock::new(restored_user));
    let (sdk_tx, sdk_rx) = mpsc::channel::<SdkEvent>(SDK_EVENT_CHANNEL_CAPACITY);
    let (ack_tx, ack_rx) = mpsc::channel::<proto::BatchReadAck>(READ_ACK_CHANNEL_CAPACITY);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (outbox, sync, media) = build_sync_and_media_services(
        &config,
        &storage,
        &http,
        &secret_store,
        &phase4,
        &current_user_id,
        sdk_tx,
    )?;
    let ack_batcher =
        AsyncReadAckBatcher::spawn(Duration::from_millis(DEFAULT_BATCH_WINDOW_MS), ack_tx);
    let heartbeat_tracker = Arc::new(AdaptiveHeartbeatTracker::new(
        Duration::from_secs(ADAPTIVE_FOREGROUND_DEFAULT_SECS),
        Duration::from_secs(ADAPTIVE_MIN_STEP_DOWN_SECS),
    ));

    let runtime = Arc::new(CoreRuntime::from_parts(CoreRuntimeParts {
        config,
        storage: storage.clone(),
        secret_store,
        mobile_secrets,
        http,
        outbox,
        sync,
        media,
        ack_batcher,
        call_state: CallRuntimeState::new(),
        phase4,
        heartbeat_tracker,
        ws: AsyncRwLock::new(None),
        ws_supervisor: WsSupervisorState::new(),
        lifecycle: RwLock::new(AppLifecyclePhase::Foreground),
        network: RwLock::new(NetworkStatus::Online),
        current_user_id,
        shutdown_tx,
    }));
    tokio::spawn(run_sdk_event_bridge(storage, sdk_rx, shutdown_rx.clone()));
    tokio::spawn(run_read_ack_sender(
        Arc::clone(&runtime),
        ack_rx,
        shutdown_rx,
    ));
    Ok(runtime)
}

async fn restore_session_and_heal_previews(
    storage: &LocalStorage,
    http: &HttpClient,
) -> Result<Option<String>, CoreError> {
    let restored_user = read_non_empty_meta(storage, META_CURRENT_USER_ID).await?;
    let _ = storage
        .writer()
        .heal_legacy_conversation_previews(restored_user.clone())
        .await?;
    if let Some(device_id) = read_non_empty_meta(storage, META_DEVICE_ID).await? {
        http.set_session_credentials(None, Some(device_id));
    }
    Ok(restored_user)
}

fn build_sync_and_media_services(
    config: &CoreInitConfig,
    storage: &LocalStorage,
    http: &HttpClient,
    secret_store: &Arc<dyn SecretStore>,
    phase4: &Arc<Phase4RuntimeState>,
    current_user_id: &Arc<RwLock<Option<String>>>,
    sdk_tx: mpsc::Sender<SdkEvent>,
) -> Result<(OutboxDispatcher, WatermarkSyncEngine, MediaTransferService), CoreError> {
    let e2ee_bridge = Arc::new(CoreE2eeSyncBridge::new(
        Arc::clone(phase4),
        http.clone(),
        storage.clone(),
        Arc::clone(secret_store),
        Arc::clone(current_user_id),
    ));
    let media = MediaTransferService::new(
        http.clone(),
        storage.clone(),
        &config.media_cache_dir_path,
        Some(sdk_tx.clone()),
    )?;
    let outbox = OutboxDispatcher::new(
        storage.clone(),
        BackoffConfig::default(),
        Some(sdk_tx.clone()),
    )
    .with_e2ee_encryptor(Arc::clone(&e2ee_bridge) as Arc<dyn crate::sync::OutboxE2eeEncryptor>)
    .with_media_service(media.clone())
    .with_current_user_id(Arc::clone(current_user_id));
    let sync = WatermarkSyncEngine::new(storage.clone(), Some(sdk_tx))
        .with_e2ee_decryptor(e2ee_bridge)
        .with_current_user_id(Arc::clone(current_user_id));
    Ok((outbox, sync, media))
}

fn build_secret_store(
    config: &CoreInitConfig,
    force_volatile_desktop: bool,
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
    } else if force_volatile_desktop {
        let desktop = Arc::new(KeyringSecretStore::new_volatile_fallback(
            DEFAULT_SECRET_SERVICE,
        ));
        (desktop, None)
    } else {
        let desktop = Arc::new(KeyringSecretStore::new(DEFAULT_SECRET_SERVICE));
        (desktop, None)
    }
}

fn runtime_slot() -> &'static RwLock<Option<Arc<CoreRuntime>>> {
    RUNTIME_SLOT.get_or_init(|| RwLock::new(None))
}

pub(super) fn swap_runtime(
    next: Option<Arc<CoreRuntime>>,
) -> Result<Option<Arc<CoreRuntime>>, CoreError> {
    let mut guard = runtime_slot()
        .write()
        .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
    Ok(std::mem::replace(&mut *guard, next))
}

//! Storage opening, secret store construction, and runtime bootstrap helpers for `CoreRuntime`.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chat_proto::v1 as proto;
use tokio::sync::{RwLock as AsyncRwLock, mpsc, watch};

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
use super::dto::{AppLifecyclePhase, CoreEvent, CoreInitConfig, NetworkStatus};
use super::error::{CoreError, CoreErrorCode};
use super::event_bridge::{publish_event, run_read_ack_sender, run_sdk_event_bridge};
use super::mappers::to_memory_profile;
use super::runtime::{CoreRuntime, META_CURRENT_USER_ID, META_DEVICE_ID, read_non_empty_meta};
use super::ws_connector::WsSupervisorState;

const SDK_EVENT_CHANNEL_CAPACITY: usize = 256;
const READ_ACK_CHANNEL_CAPACITY: usize = 64;

pub(super) fn validate_init_config(config: &CoreInitConfig) -> Result<(), CoreError> {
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
    let (secret_store, mobile_secrets) =
        build_secret_store(&config, force_volatile_desktop_secrets);
    let http = HttpClient::new(
        &HttpClientConfig::new(&config.server_base_url),
        Arc::clone(&secret_store),
    )?;
    let restored_user = read_non_empty_meta(&storage, META_CURRENT_USER_ID).await?;
    if let Some(device_id) = read_non_empty_meta(&storage, META_DEVICE_ID).await? {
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

    let heartbeat_tracker = Arc::new(AdaptiveHeartbeatTracker::new(
        Duration::from_secs(ADAPTIVE_FOREGROUND_DEFAULT_SECS),
        Duration::from_secs(ADAPTIVE_MIN_STEP_DOWN_SECS),
    ));

    let runtime = Arc::new(CoreRuntime::from_parts(super::runtime::CoreRuntimeParts {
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
        heartbeat_tracker,
        ws: AsyncRwLock::new(None),
        ws_supervisor: WsSupervisorState::new(),
        lifecycle: RwLock::new(AppLifecyclePhase::Foreground),
        network: RwLock::new(NetworkStatus::Online),
        current_user_id: RwLock::new(restored_user),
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

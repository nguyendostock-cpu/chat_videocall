//! Lifecycle, OS event stream, maintenance, and Zero-PII diagnostics FRB v2 APIs (`US-007`, `US-008`, `US-016`, `US-024`).

use std::path::Path;

use chrono::Utc;
use tokio::fs;
use tokio::sync::broadcast;

use crate::frb_generated::StreamSink;
use crate::storage::CURRENT_SCHEMA_VERSION;
use crate::storage::writer::DEFAULT_INCREMENTAL_VACUUM_PAGES;

use super::dto::{
    AppLifecyclePhase, ConnectionStateDto, CoreEvent, CoreInitConfig, MaintenanceReportDto,
    NetworkStatus,
};
use super::dto_events::CoreEventEnvelope;
use super::error::{CoreError, CoreErrorCode};
use super::phase4_transport_bridge::record_sqlite_health_telemetry;
use super::runtime::{
    get_runtime, init_runtime, publish_event, shutdown_runtime, subscribe_event_bus,
};
use super::ws_connector::sync_ws_lifecycle;

const SQLITE_PAGE_SIZE_BYTES: u64 = 4_096;

/// Initializes the singleton `core-sdk` runtime (`SQLite` WAL + `FTS5` `vi_norm` + `SecretStore` + HTTP/WS).
pub async fn init_core_sdk(config: CoreInitConfig) -> Result<(), CoreError> {
    init_runtime(config).await
}

/// Gracefully flushes `SQLite` WAL, closes active WebSocket sessions, and stops background tasks.
pub async fn shutdown_core_sdk() -> Result<(), CoreError> {
    shutdown_runtime().await
}

/// Subscribes Flutter to the bounded `CoreEventEnvelope` stream pushed asynchronously from `core-sdk`.
pub async fn subscribe_events(sink: StreamSink<CoreEventEnvelope>) -> Result<(), CoreError> {
    let mut rx = subscribe_event_bus();
    loop {
        match rx.recv().await {
            Ok(event) => {
                if let Some(envelope) = CoreEventEnvelope::try_from_core_event(event)
                    && sink.add(envelope).is_err()
                {
                    break;
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
    Ok(())
}

/// Hydrates the mobile native Keychain/Keystore refresh token into `core-sdk` without echoing back.
pub fn set_mobile_secret_tokens(refresh_token: Option<String>) -> Result<(), CoreError> {
    let rt = get_runtime()?;
    rt.hydrate_mobile_refresh_token(refresh_token)
}

/// Notifies `core-sdk` of host OS foreground/background/detached lifecycle transitions (`US-024`).
pub async fn on_app_lifecycle_changed(state: AppLifecyclePhase) -> Result<(), CoreError> {
    let rt = get_runtime()?;
    rt.set_lifecycle_phase(state);
    super::sfu_bridge::sync_sfu_lifecycle(&rt, state).await;
    match state {
        AppLifecyclePhase::Foreground => {
            sync_ws_lifecycle(&rt).await;
            rt.notify_lifecycle_foreground();
        }
        AppLifecyclePhase::Background => {
            let _ = rt.ack_batcher().flush_now().await;
            if rt.config().platform.is_mobile() {
                sync_ws_lifecycle(&rt).await;
                if !rt.call_state().has_active_call() {
                    rt.wake_ws_supervisor();
                }
            }
        }
        AppLifecyclePhase::Detached => {
            let _ = rt.ack_batcher().flush_now().await;
            rt.clear_ws().await;
            rt.wake_ws_supervisor();
            publish_event(CoreEvent::ConnectionStateChanged {
                state: ConnectionStateDto::Offline,
            });
        }
    }
    Ok(())
}

/// Notifies `core-sdk` of host network reachability changes (triggers immediate reconnect + outbox drain).
pub async fn on_network_changed(status: NetworkStatus) -> Result<(), CoreError> {
    let rt = get_runtime()?;
    rt.set_network_status(status);
    rt.phase4().on_network_changed(status);
    match status {
        NetworkStatus::Online => {
            rt.notify_network_online();
        }
        NetworkStatus::Offline => {
            rt.clear_ws().await;
            rt.wake_ws_supervisor();
            publish_event(CoreEvent::ConnectionStateChanged {
                state: ConnectionStateDto::Offline,
            });
        }
    }
    Ok(())
}

/// Runs idle `SQLite` maintenance (`wal_checkpoint(TRUNCATE)` + `incremental_vacuum`) (`US-008`).
pub async fn run_idle_maintenance() -> Result<MaintenanceReportDto, CoreError> {
    let rt = get_runtime()?;
    let stats = rt
        .storage()
        .writer()
        .run_idle_maintenance(DEFAULT_INCREMENTAL_VACUUM_PAGES)
        .await?;
    let checkpointed_pages = u64::try_from(stats.checkpoint.checkpointed_pages.max(0)).unwrap_or(0);
    let reclaimed_bytes = checkpointed_pages.saturating_mul(SQLITE_PAGE_SIZE_BYTES);
    let busy_count = u32::try_from(stats.checkpoint.busy.max(0)).unwrap_or(0);
    record_sqlite_health_telemetry(&rt, busy_count, reclaimed_bytes, None);
    Ok(MaintenanceReportDto {
        reclaimed_bytes,
        wal_checkpointed: stats.checkpoint.busy == 0,
    })
}

/// Exports a Zero-PII diagnostic snapshot JSON file to `dest_path` (`US-036`).
pub async fn export_diagnostic_logs(dest_path: String) -> Result<String, CoreError> {
    if dest_path.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let target = Path::new(&dest_path);
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .await
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
    }

    let snapshot = serde_json::json!({
        "exported_at_ms": Utc::now().timestamp_millis(),
        "service": "core-sdk",
        "platform": rt.config().platform.as_wire_str(),
        "app_version": rt.config().app_version,
        "schema_version": CURRENT_SCHEMA_VERSION,
        "secret_backend": format!("{:?}", rt.secret_backend_kind()),
        "lifecycle_phase": format!("{:?}", rt.lifecycle_phase()),
        "network_status": format!("{:?}", rt.network_status()),
        "has_active_session": rt.http().current_access_token().is_some(),
        "ws_connected": rt.current_ws().await.is_some(),
    });
    let payload = serde_json::to_vec_pretty(&snapshot)
        .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
    fs::write(target, payload)
        .await
        .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
    Ok(dest_path)
}

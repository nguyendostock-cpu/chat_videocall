//! Background WebSocket connect, initial watermark sync, and outbox drain tasks for `CoreRuntime`.

use std::sync::Arc;

use chrono::Utc;
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::secrets::SecretString;
use crate::transport::{WsClientConfig, WsClientHandle, WsPushEvent};

use super::dto::{ConnectionStateDto, CoreEvent, NetworkStatus};
use super::event_bridge::run_ws_push_consumer;
use super::mappers::to_proto_platform;
use super::runtime::{CoreRuntime, publish_event};

/// Spawns a background outbox drain if a WebSocket session is currently active.
pub(super) fn spawn_outbox_drain(runtime: &Arc<CoreRuntime>) {
    let rt = Arc::clone(runtime);
    tokio::spawn(async move {
        let Some(ws) = rt.current_ws().await else {
            return;
        };
        let now_ms = Utc::now().timestamp_millis();
        if let Err(err) = rt.outbox().drain_ready(&ws, now_ms, 64).await {
            warn!(
                target: "core_sdk::api::ws_connector",
                error_code = err.code().as_str(),
                "background outbox drain failed"
            );
        }
    });
}

/// Spawns a non-blocking WebSocket handshake + Batched Watermark Sync when online & authenticated.
pub(super) fn spawn_connect_ws_if_ready(runtime: &Arc<CoreRuntime>) {
    if runtime.network_status() == NetworkStatus::Offline {
        return;
    }
    let Some(access_token) = runtime.http().current_access_token() else {
        return;
    };
    let Some(device_id) = runtime.http().current_device_id() else {
        return;
    };
    let rt = Arc::clone(runtime);
    tokio::spawn(async move {
        connect_and_sync_ws(&rt, access_token, device_id).await;
    });
}

async fn connect_and_sync_ws(
    runtime: &Arc<CoreRuntime>,
    access_token: SecretString,
    device_id: String,
) {
    if runtime.current_ws().await.is_some() {
        spawn_outbox_drain(runtime);
        return;
    }
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Connecting,
    });
    let ws_cfg = WsClientConfig::new(
        runtime.config().ws_url.clone(),
        access_token,
        device_id,
        to_proto_platform(runtime.config().platform),
        runtime.config().app_version.clone(),
    );
    match WsClientHandle::connect(ws_cfg).await {
        Ok((handle, push_rx)) => on_ws_connected(runtime, handle, push_rx).await,
        Err(err) => {
            debug!(
                target: "core_sdk::api::ws_connector",
                error_code = err.code().as_str(),
                "websocket connection attempt deferred"
            );
            publish_event(CoreEvent::ConnectionStateChanged {
                state: ConnectionStateDto::Offline,
            });
        }
    }
}

async fn on_ws_connected(
    runtime: &Arc<CoreRuntime>,
    handle: WsClientHandle,
    push_rx: mpsc::Receiver<WsPushEvent>,
) {
    runtime.set_ws(handle.clone()).await;
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Connected,
    });
    let shutdown_rx = runtime.subscribe_shutdown();
    tokio::spawn(run_ws_push_consumer(
        Arc::clone(runtime),
        push_rx,
        shutdown_rx,
    ));
    let now_ms = Utc::now().timestamp_millis();
    if let Err(err) = runtime.sync().sync_all(&handle, now_ms).await {
        warn!(
            target: "core_sdk::api::ws_connector",
            error_code = err.code().as_str(),
            "initial watermark sync failed"
        );
    }
    let _ = runtime.outbox().drain_ready(&handle, now_ms, 64).await;
}

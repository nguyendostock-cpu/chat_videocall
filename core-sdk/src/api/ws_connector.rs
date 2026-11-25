//! Background WebSocket reconnect supervisor, initial watermark sync, and outbox drain tasks.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::secrets::SecretString;
use crate::transport::{
    ActiveTransportHandle, CoreErrorCode as TransportCode, ExponentialBackoff, TransportConnector,
    WsClientConfig, WsLifecycleState, WsPushEvent,
};

use super::conversation_sync::{hydrate_conversation_metadata, sync_remote_conversations};
use super::dto::{AppLifecyclePhase, ConnectionStateDto, CoreEvent, NetworkStatus};
use super::error::CoreErrorCode;
use super::event_bridge::run_ws_push_consumer;
use super::mappers::to_proto_platform;
use super::phase4_transport_bridge::{build_quic_config_for_ws_url, record_transport_outcome};
use super::runtime::{CoreRuntime, publish_event};
pub(super) use super::ws_supervisor::WsSupervisorState;

enum AttemptOutcome {
    Connected(ActiveTransportHandle, mpsc::Receiver<WsPushEvent>),
    RetryAfterBackoff,
    Stop,
}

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

/// Records the `ServerDraining` reconnect jitter delay to apply after the socket closes.
pub(super) fn record_server_draining_delay(runtime: &CoreRuntime, delay_ms: u64) {
    runtime.ws_supervisor().set_drain_delay_ms(delay_ms);
}

/// Resets exponential backoff & adaptive heartbeat step-down, triggering immediate WS reconnect.
pub(super) fn notify_network_online(runtime: &Arc<CoreRuntime>) {
    let _reset_interval = runtime.heartbeat_tracker().on_network_changed();
    runtime.ws_supervisor().set_drain_delay_ms(0);
    runtime.ws_supervisor().request_backoff_reset();
    spawn_connect_ws_if_ready(runtime);
}

/// Forwards the current OS lifecycle and active-call guard to the live WebSocket session (`US-024`).
pub(super) async fn sync_ws_lifecycle(runtime: &CoreRuntime) {
    let Some(ws) = runtime.current_ws().await else {
        return;
    };
    let ws_state = match runtime.lifecycle_phase() {
        AppLifecyclePhase::Foreground => WsLifecycleState::Foreground,
        AppLifecyclePhase::Background | AppLifecyclePhase::Detached => WsLifecycleState::Background,
    };
    ws.set_lifecycle_state(ws_state, runtime.call_state().has_active_call())
        .await;
}

/// Resets exponential backoff and triggers immediate WS reconnection on foreground resume.
pub(super) fn notify_lifecycle_foreground(runtime: &Arc<CoreRuntime>) {
    runtime.ws_supervisor().request_backoff_reset();
    spawn_connect_ws_if_ready(runtime);
}

/// Triggers the WS reconnect supervisor after an unexpected or server-draining disconnect.
pub(super) fn notify_ws_disconnected(runtime: &Arc<CoreRuntime>) {
    spawn_connect_ws_if_ready(runtime);
}

/// Spawns a single non-overlapping WebSocket reconnect supervisor when online & authenticated.
pub(super) fn spawn_connect_ws_if_ready(runtime: &Arc<CoreRuntime>) {
    if !can_attempt_ws_connect(runtime) {
        return;
    }
    if runtime.ws_supervisor().try_start() {
        let rt = Arc::clone(runtime);
        tokio::spawn(async move {
            run_ws_reconnect_supervisor(rt).await;
        });
    } else {
        runtime.ws_supervisor().wake();
    }
}

fn can_attempt_ws_connect(runtime: &CoreRuntime) -> bool {
    if *runtime.subscribe_shutdown().borrow() {
        return false;
    }
    if runtime.network_status() != NetworkStatus::Online {
        return false;
    }
    let lifecycle = runtime.lifecycle_phase();
    if lifecycle == AppLifecyclePhase::Detached {
        return false;
    }
    if runtime.config().platform.is_mobile()
        && lifecycle == AppLifecyclePhase::Background
        && !runtime.call_state().has_active_call()
    {
        return false;
    }
    if runtime.current_user_id().is_none() || runtime.http().current_device_id().is_none() {
        return false;
    }
    runtime.http().current_access_token().is_some() || runtime.has_refresh_token().unwrap_or(false)
}

async fn run_ws_reconnect_supervisor(runtime: Arc<CoreRuntime>) {
    let connected = {
        let _guard = runtime.ws_supervisor().run_guard();
        supervisor_connect_loop(&runtime).await
    };
    if let Some((handle, push_rx)) = connected {
        finish_ws_connected(&runtime, handle, push_rx).await;
    }
}

async fn supervisor_connect_loop(
    runtime: &Arc<CoreRuntime>,
) -> Option<(ActiveTransportHandle, mpsc::Receiver<WsPushEvent>)> {
    let mut backoff = ExponentialBackoff::new(runtime.ws_supervisor().backoff_config());
    let mut shutdown_rx = runtime.subscribe_shutdown();

    loop {
        if !can_attempt_ws_connect(runtime) {
            return None;
        }
        if runtime.current_ws().await.is_some() {
            spawn_outbox_drain(runtime);
            return None;
        }

        let drain_ms = runtime.ws_supervisor().take_drain_delay_ms();
        if drain_ms > 0 {
            runtime
                .ws_supervisor()
                .sleep_interruptible(Duration::from_millis(drain_ms), &mut shutdown_rx)
                .await;
            if !can_attempt_ws_connect(runtime) || runtime.current_ws().await.is_some() {
                return None;
            }
        }
        if runtime.ws_supervisor().take_backoff_reset() {
            backoff.reset();
        }

        match attempt_single_ws_connect(runtime).await {
            AttemptOutcome::Connected(handle, push_rx) => {
                backoff.reset();
                runtime.set_ws(handle.clone()).await;
                return Some((handle, push_rx));
            }
            AttemptOutcome::Stop => return None,
            AttemptOutcome::RetryAfterBackoff => {
                publish_event(CoreEvent::ConnectionStateChanged {
                    state: ConnectionStateDto::Offline,
                });
                let delay = backoff.next_delay();
                runtime
                    .ws_supervisor()
                    .sleep_interruptible(delay, &mut shutdown_rx)
                    .await;
            }
        }
    }
}

async fn attempt_single_ws_connect(runtime: &Arc<CoreRuntime>) -> AttemptOutcome {
    let Some(device_id) = runtime.http().current_device_id() else {
        return AttemptOutcome::Stop;
    };
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Connecting,
    });
    let access_token = match runtime.http().ensure_valid_access_token().await {
        Ok(tok) => tok,
        Err(err) => return classify_refresh_error(runtime, err.code()).await,
    };
    connect_with_token(runtime, access_token, device_id).await
}

async fn connect_with_token(
    runtime: &Arc<CoreRuntime>,
    access_token: SecretString,
    device_id: String,
) -> AttemptOutcome {
    let platform = to_proto_platform(runtime.config().platform);
    let smart_hb = runtime.phase4().smart_heartbeat();
    let mut ws_cfg = WsClientConfig::new(
        runtime.config().ws_url.clone(),
        access_token.clone(),
        device_id.clone(),
        platform,
        runtime.config().app_version.clone(),
    );
    ws_cfg.heartbeat_tracker = Some(runtime.heartbeat_tracker());
    ws_cfg.adaptive_heartbeat = runtime.ws_supervisor().heartbeat_override();
    ws_cfg.smart_heartbeat_tracker = Some(Arc::clone(&smart_hb));

    let quic_cfg = build_quic_config_for_ws_url(
        &runtime.config().ws_url,
        access_token,
        device_id,
        platform,
        runtime.config().app_version.clone(),
        smart_hb,
    )
    .await;

    match TransportConnector::default()
        .connect(quic_cfg, ws_cfg)
        .await
    {
        Ok(outcome) => {
            record_transport_outcome(runtime, &outcome.diagnostics);
            AttemptOutcome::Connected(outcome.handle, outcome.push_rx)
        }
        Err(err) => classify_ws_connect_error(runtime, err.code()).await,
    }
}

async fn classify_refresh_error(runtime: &Arc<CoreRuntime>, code: TransportCode) -> AttemptOutcome {
    if matches!(
        code,
        TransportCode::SessionRevoked
            | TransportCode::SessionCompromised
            | TransportCode::Unauthenticated
    ) {
        handle_terminal_auth_failure(runtime, code).await;
        return AttemptOutcome::Stop;
    }
    debug!(
        target: "core_sdk::api::ws_connector",
        error_code = code.as_str(),
        "token refresh before WS connect deferred"
    );
    AttemptOutcome::RetryAfterBackoff
}

async fn classify_ws_connect_error(
    runtime: &Arc<CoreRuntime>,
    code: TransportCode,
) -> AttemptOutcome {
    if matches!(
        code,
        TransportCode::SessionRevoked | TransportCode::SessionCompromised
    ) {
        handle_terminal_auth_failure(runtime, code).await;
        return AttemptOutcome::Stop;
    }
    if code == TransportCode::Unauthenticated {
        runtime.http().invalidate_access_token();
    }
    debug!(
        target: "core_sdk::api::ws_connector",
        error_code = code.as_str(),
        "websocket connection attempt deferred"
    );
    AttemptOutcome::RetryAfterBackoff
}

async fn handle_terminal_auth_failure(runtime: &Arc<CoreRuntime>, code: TransportCode) {
    let api_code = CoreErrorCode::from_transport(code);
    runtime.clear_session_identity().await;
    runtime.clear_ws().await;
    publish_event(CoreEvent::ForceLoggedOut {
        code: api_code,
        user_hint_key: api_code.user_hint_key().to_owned(),
    });
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Offline,
    });
}

async fn finish_ws_connected(
    runtime: &Arc<CoreRuntime>,
    handle: ActiveTransportHandle,
    push_rx: mpsc::Receiver<WsPushEvent>,
) {
    publish_event(CoreEvent::ConnectionStateChanged {
        state: ConnectionStateDto::Connected,
    });
    let shutdown_rx = runtime.subscribe_shutdown();
    tokio::spawn(run_ws_push_consumer(
        Arc::clone(runtime),
        push_rx,
        shutdown_rx,
    ));
    sync_background_lifecycle(runtime, &handle).await;
    let rt_recovery = Arc::clone(runtime);
    tokio::spawn(async move {
        super::call_recovery::sync_active_calls_after_ws_connect(&rt_recovery).await;
    });
    run_initial_sync_and_outbox(runtime, &handle).await;
}

async fn sync_background_lifecycle(runtime: &Arc<CoreRuntime>, handle: &ActiveTransportHandle) {
    if runtime.config().platform.is_mobile()
        && runtime.lifecycle_phase() == AppLifecyclePhase::Background
    {
        handle
            .set_lifecycle_state(
                WsLifecycleState::Background,
                runtime.call_state().has_active_call(),
            )
            .await;
    }
}

async fn run_initial_sync_and_outbox(runtime: &Arc<CoreRuntime>, handle: &ActiveTransportHandle) {
    let now_ms = Utc::now().timestamp_millis();
    let discovered = match runtime.sync().sync_all(handle, now_ms).await {
        Ok(summary) => summary.discovered_conversation_ids,
        Err(err) => {
            log_connector_warning("initial watermark sync failed", err.code().as_str());
            Vec::new()
        }
    };
    if !discovered.is_empty() {
        for conv_id in &discovered {
            let hydrated = hydrate_conversation_metadata(runtime, conv_id).await;
            if !hydrated {
                let _ = runtime
                    .sync()
                    .ensure_discovered_conversation(conv_id, now_ms)
                    .await;
            }
        }
        if let Err(err) = runtime
            .sync()
            .sync_all(handle, Utc::now().timestamp_millis())
            .await
        {
            log_connector_warning("discovered watermark sync failed", err.code().as_str());
        }
    }
    if let Err(err) = runtime.outbox().drain_ready(handle, now_ms, 64).await {
        log_connector_warning("post-connect outbox drain failed", err.code().as_str());
    }
    if rt_has_untitled(runtime).await {
        let rt_bg = Arc::clone(runtime);
        let handle_bg = handle.clone();
        tokio::spawn(async move {
            if sync_remote_conversations(&rt_bg).await
                && let Err(err) = rt_bg
                    .sync()
                    .sync_all(&handle_bg, Utc::now().timestamp_millis())
                    .await
            {
                log_connector_warning("post-remote-sync watermark failed", err.code().as_str());
            }
        });
    }
}

async fn rt_has_untitled(runtime: &CoreRuntime) -> bool {
    runtime
        .storage()
        .reader()
        .has_untitled_conversations()
        .await
        .unwrap_or(false)
}

fn log_connector_warning(message: &str, error_code: &str) {
    warn!(
        target: "core_sdk::api::ws_connector",
        error_code,
        "{message}"
    );
}

//! Bounded `SdkEvent -> CoreEvent` bridge and WebSocket push/read-ack background loops.

use std::sync::{Arc, OnceLock};

use chrono::Utc;
use tokio::sync::{broadcast, mpsc, watch};
use tracing::{debug, warn};

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::storage::LocalStorage;
use crate::transport::{SdkEvent, WsPushEvent, WsTransport as _};

use super::conversation_sync::spawn_hydrate_if_title_missing;
use super::dto::{ConnectionStateDto, CoreEvent};
use super::error::CoreErrorCode;
use super::event_queries::translate_sdk_event;
use super::runtime::CoreRuntime;
use super::ws_connector::{notify_ws_disconnected, record_server_draining_delay};

const EVENT_BUS_CAPACITY: usize = 256;

static EVENT_BUS: OnceLock<broadcast::Sender<CoreEvent>> = OnceLock::new();

/// Returns the global bounded [`CoreEvent`] broadcast bus.
#[must_use]
pub(super) fn event_bus() -> &'static broadcast::Sender<CoreEvent> {
    EVENT_BUS.get_or_init(|| {
        let (tx, _rx) = broadcast::channel(EVENT_BUS_CAPACITY);
        tx
    })
}

/// Publishes a [`CoreEvent`] onto the global bounded event bus.
pub(super) fn publish_event(event: CoreEvent) {
    // Normal for send to return Err when no Flutter StreamSink is attached yet.
    let _ = event_bus().send(event);
}

/// Subscribes a new receiver to the global [`CoreEvent`] broadcast bus.
#[must_use]
pub(super) fn subscribe_event_bus() -> broadcast::Receiver<CoreEvent> {
    event_bus().subscribe()
}

/// Background task bridging internal `SdkEvent` messages into FRB [`CoreEvent`] broadcasts.
pub(super) async fn run_sdk_event_bridge(
    storage: LocalStorage,
    mut rx: mpsc::Receiver<SdkEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            maybe_event = rx.recv() => {
                let Some(event) = maybe_event else {
                    break;
                };
                if let Some(core_event) = translate_sdk_event(&storage, event).await {
                    publish_event(core_event);
                }
            }
        }
    }
}

/// Background task forwarding coalesced `BatchReadAck` frames onto the active WebSocket.
pub(super) async fn run_read_ack_sender(
    runtime: Arc<CoreRuntime>,
    mut ack_rx: mpsc::Receiver<proto::BatchReadAck>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            maybe_batch = ack_rx.recv() => {
                let Some(batch) = maybe_batch else {
                    break;
                };
                forward_read_ack_batch(&runtime, batch).await;
            }
        }
    }
}

/// Background task consuming server-pushed WebSocket events for an active WS session.
pub(super) async fn run_ws_push_consumer(
    runtime: Arc<CoreRuntime>,
    mut push_rx: mpsc::Receiver<WsPushEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            maybe_evt = push_rx.recv() => {
                let Some(evt) = maybe_evt else {
                    break;
                };
                if !handle_ws_push_event(&runtime, evt).await {
                    break;
                }
            }
        }
    }
}

async fn forward_read_ack_batch(runtime: &CoreRuntime, batch: proto::BatchReadAck) {
    let Some(ws) = runtime.current_ws().await else {
        return;
    };
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::BatchReadAck(batch)),
    };
    if let Err(err) = ws.send_fire_and_forget(payload).await {
        warn!(
            target: "core_sdk::api::event_bridge",
            error_code = err.code().as_str(),
            "failed to forward BatchReadAck over WebSocket"
        );
    }
}

async fn handle_ws_push_event(runtime: &Arc<CoreRuntime>, evt: WsPushEvent) -> bool {
    match evt {
        WsPushEvent::ServerPush(payload) => {
            handle_server_payload(runtime, *payload).await;
            true
        }
        WsPushEvent::ServerDraining {
            reconnect_delay_ms, ..
        } => {
            record_server_draining_delay(runtime, reconnect_delay_ms);
            publish_event(CoreEvent::ConnectionStateChanged {
                state: ConnectionStateDto::Draining,
            });
            true
        }
        WsPushEvent::ForceLogout { code, .. } => {
            let api_code = CoreErrorCode::from_transport(code);
            runtime.clear_session_identity().await;
            runtime.clear_ws().await;
            runtime.wake_ws_supervisor();
            publish_event(CoreEvent::ForceLoggedOut {
                code: api_code,
                user_hint_key: api_code.user_hint_key().to_owned(),
            });
            publish_event(CoreEvent::ConnectionStateChanged {
                state: ConnectionStateDto::Offline,
            });
            false
        }
        WsPushEvent::Disconnected { reason } => {
            debug!(
                target: "core_sdk::api::event_bridge",
                reason = %reason,
                "websocket push consumer disconnected"
            );
            runtime.clear_ws().await;
            publish_event(CoreEvent::ConnectionStateChanged {
                state: ConnectionStateDto::Offline,
            });
            notify_ws_disconnected(runtime);
            false
        }
    }
}

async fn handle_server_payload(runtime: &Arc<CoreRuntime>, payload: proto::WirePayload) {
    let now_ms = Utc::now().timestamp_millis();
    match payload.body {
        Some(wire_payload::Body::MessageDeliver(deliver)) => {
            if let Some(item) = deliver.message {
                handle_live_message_deliver(runtime, &item, now_ms).await;
            }
        }
        Some(wire_payload::Body::MessageEditedEvent(evt)) => {
            log_live_err(
                "MessageEditedEvent",
                runtime.sync().apply_live_edited_event(&evt).await,
            );
        }
        Some(wire_payload::Body::MessageRevokedEvent(evt)) => {
            log_live_err(
                "MessageRevokedEvent",
                runtime.sync().apply_live_revoked_event(&evt).await,
            );
        }
        Some(wire_payload::Body::ConversationEvent(evt)) => {
            handle_live_conversation_event(runtime, &evt, now_ms).await;
        }
        Some(wire_payload::Body::UserBlockSyncEvent(evt)) => {
            log_live_err(
                "UserBlockSyncEvent",
                runtime.sync().apply_live_user_block_event(&evt).await,
            );
        }
        Some(wire_payload::Body::ReadReceiptBroadcast(rcpt)) => {
            publish_event(CoreEvent::ReadReceiptUpdated {
                conversation_id: rcpt.conversation_id,
                user_id: rcpt.user_id,
                last_read_seq_id: rcpt.last_read_seq_id,
            });
        }
        Some(wire_payload::Body::CallUpgradeToSfu(upgrade)) => {
            super::sfu_bridge::handle_call_upgrade_to_sfu(runtime, upgrade, now_ms).await;
        }
        Some(wire_payload::Body::SfuEvent(sfu)) => {
            super::sfu_bridge::handle_sfu_event(runtime, sfu, now_ms).await;
        }
        Some(wire_payload::Body::ReconnectMedia(rec)) => {
            super::sfu_bridge::handle_reconnect_media(runtime, rec, now_ms);
        }
        Some(other) => {
            let _handled =
                super::call_events::handle_call_server_payload(runtime, other, now_ms).await;
        }
        None => {}
    }
}

fn log_live_err<T>(event_name: &'static str, res: Result<T, crate::transport::TransportError>) {
    if let Err(err) = res {
        warn!(
            target: "core_sdk::api::event_bridge",
            event = event_name,
            error_code = err.code().as_str(),
            "failed to apply live WebSocket push event"
        );
    }
}

async fn handle_live_conversation_event(
    runtime: &Arc<CoreRuntime>,
    evt: &proto::ConversationEvent,
    now_ms: i64,
) {
    let needs_title = evt.event_kind == "CREATED" && evt.new_title.trim().is_empty();
    let current_user = runtime.current_user_id();
    let res = runtime
        .sync()
        .apply_live_conversation_event(evt, current_user.as_deref(), now_ms)
        .await;
    let ok = res.is_ok();
    log_live_err("ConversationEvent", res);
    if ok && needs_title {
        spawn_hydrate_if_title_missing(runtime, evt.conversation_id.clone());
    }
}

async fn handle_live_message_deliver(
    runtime: &Arc<CoreRuntime>,
    item: &proto::MessageItem,
    now_ms: i64,
) {
    match runtime.sync().apply_live_message(item, now_ms).await {
        Ok(Some(gap_req)) => {
            fill_detected_live_gap(runtime, &gap_req, item.seq_id, now_ms).await;
            spawn_hydrate_if_title_missing(runtime, item.conversation_id.clone());
        }
        Ok(None) => {
            spawn_hydrate_if_title_missing(runtime, item.conversation_id.clone());
        }
        Err(err) => log_live_err("MessageDeliver", Err::<(), _>(err)),
    }
}

async fn fill_detected_live_gap(
    runtime: &Arc<CoreRuntime>,
    gap_req: &proto::FetchDeltaRangeRequest,
    seq_id: u64,
    now_ms: i64,
) {
    let Some(ws) = runtime.current_ws().await else {
        return;
    };
    log_live_err(
        "FetchDeltaRange",
        runtime
            .sync()
            .fill_live_gap(&ws, gap_req, seq_id, now_ms)
            .await,
    );
}

//! Bounded `SdkEvent -> CoreEvent` bridge and WebSocket push/read-ack background loops.

use std::sync::{Arc, OnceLock};

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use tokio::sync::{broadcast, mpsc, watch};
use tracing::{debug, warn};

use crate::storage::LocalStorage;
use crate::transport::{SdkEvent, WsPushEvent, WsTransport as _};

use super::dto::{ConnectionStateDto, CoreEvent};
use super::dto_calls::CallSignalEventDto;
use super::error::CoreErrorCode;
use super::event_queries::{load_conversation_or_fallback, load_message_or_fallback};
use super::mappers::{map_connection_state, map_marker_kind, map_media_transfer_state};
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
            let current_user = runtime.current_user_id();
            log_live_err(
                "ConversationEvent",
                runtime
                    .sync()
                    .apply_live_conversation_event(&evt, current_user.as_deref(), now_ms)
                    .await,
            );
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
            let _ = super::call_events::handle_call_server_payload(runtime, other, now_ms).await;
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

async fn handle_live_message_deliver(
    runtime: &Arc<CoreRuntime>,
    item: &proto::MessageItem,
    now_ms: i64,
) {
    match runtime.sync().apply_live_message(item, now_ms).await {
        Ok(Some(gap_req)) => {
            fill_detected_live_gap(runtime, &gap_req, item.seq_id, now_ms).await;
        }
        Ok(None) => {}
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

async fn translate_sdk_event(storage: &LocalStorage, event: SdkEvent) -> Option<CoreEvent> {
    match event {
        SdkEvent::ConnectionStateChanged { state } => Some(CoreEvent::ConnectionStateChanged {
            state: map_connection_state(state),
        }),
        SdkEvent::ForceLoggedOut {
            code,
            user_hint_key,
        } => Some(CoreEvent::ForceLoggedOut {
            code: CoreErrorCode::from_transport(code),
            user_hint_key,
        }),
        SdkEvent::ConversationUpserted { conversation_id } => {
            let conversation = load_conversation_or_fallback(storage, &conversation_id).await;
            Some(CoreEvent::ConversationUpserted { conversation })
        }
        SdkEvent::ConversationRemoved { conversation_id } => {
            Some(CoreEvent::ConversationRemoved { conversation_id })
        }
        SdkEvent::ConversationMembersChanged { conversation_id } => {
            Some(CoreEvent::ConversationMembersChanged { conversation_id })
        }
        SdkEvent::MessageUpserted {
            conversation_id,
            client_msg_id,
            server_msg_id,
            seq_id,
            send_status,
        } => {
            let dto = load_message_or_fallback(
                storage,
                &conversation_id,
                &client_msg_id,
                server_msg_id,
                seq_id,
                send_status,
            )
            .await;
            Some(CoreEvent::MessageUpserted {
                message: Box::new(dto),
            })
        }
        other => translate_aux_sdk_event(other),
    }
}

fn translate_aux_sdk_event(event: SdkEvent) -> Option<CoreEvent> {
    match event {
        SdkEvent::MessageRevoked {
            conversation_id,
            server_msg_id,
        } => Some(CoreEvent::MessageRevoked {
            conversation_id,
            server_msg_id,
        }),
        SdkEvent::TimelineMarkerInserted {
            conversation_id,
            kind,
        } => Some(CoreEvent::TimelineMarkerInserted {
            conversation_id,
            kind: map_marker_kind(kind),
        }),
        SdkEvent::ReadReceiptUpdated {
            conversation_id,
            user_id,
            last_read_seq_id,
        } => Some(CoreEvent::ReadReceiptUpdated {
            conversation_id,
            user_id,
            last_read_seq_id,
        }),
        SdkEvent::MediaTransferProgress {
            media_id,
            transferred_bytes,
            total_bytes,
            state,
            local_path,
        } => Some(CoreEvent::MediaTransferProgress {
            media_id,
            transferred_bytes,
            total_bytes,
            state: map_media_transfer_state(state),
            local_path,
        }),
        SdkEvent::ServerDraining { .. } => Some(CoreEvent::ConnectionStateChanged {
            state: ConnectionStateDto::Draining,
        }),
        SdkEvent::UserBlockSynced {
            blocked_user_id,
            is_blocked,
            ..
        } => Some(CoreEvent::UserBlockSynced {
            user_id: blocked_user_id,
            is_blocked,
        }),
        SdkEvent::CallSignalPayload { .. } => Some(CoreEvent::CallSignalReceived {
            event: CallSignalEventDto {
                call_id: String::new(),
                event_type: "SIGNAL".to_owned(),
                payload_json: "{}".to_owned(),
            },
        }),
        _ => None,
    }
}

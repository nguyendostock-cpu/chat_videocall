//! WebSocket connection registry, fanout hub, `ForceLogout`, `ServerDraining` & broker bridge (`WP-03`).
//!
//! Coordinates:
//! - Active authenticated WebSocket sessions indexed by `conn_id` and `user_id`.
//! - Global byte-budgeted send buffers (`GlobalWsSendBufferBytes`) + automatic slow-consumer eviction.
//! - Immediate `ForceLogout` delivery by `user_id` or `(user_id, device_id)` with hard `<= 3s` close deadline.
//! - Graceful Shutdown (`US-040`, `system-architecture.md` §3.5): `ServerDraining` with jitter
//!   `1_000..=15_000 ms`, in-flight task tracking (`InFlightGuard`), and `30s` drain convergence.
//! - Event bus integration with `chat_sync_engine::broker::{MessageBroker, BrokerTopic, BrokerEvent}`.

mod drain;
mod registry;

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, RwLock};

use tokio::sync::{Notify, watch};
use tracing::warn;
use uuid::Uuid;

use chat_common::clock::{Clock, SystemClock};
use chat_common::config::RuntimeConfigStore;
use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::broker::{
    BrokerEvent, BrokerRecvError, BrokerSubscription, BrokerTopic, MessageBroker,
};

pub use drain::{
    DEFAULT_GRACEFUL_SHUTDOWN_TIMEOUT, DEFAULT_SHUTDOWN_DEADLINE_MS, DrainReport,
    FORCE_LOGOUT_CLOSE_DEADLINE, InFlightGuard, MAX_DRAIN_JITTER_MS, MIN_DRAIN_JITTER_MS,
    ShutdownSummary,
};
use registry::HubRegistry;
pub use registry::{ConnectionRegistration, ForceCloseReason, RegisteredSessionInfo};

use crate::ws::send_queue::{
    DEFAULT_CONN_SEND_CAP_BYTES, FramePriority, GlobalWsSendBufferBytes,
    VPS_2GB_GLOBAL_SEND_CAP_BYTES,
};

/// Central WebSocket connection registry, backpressure hub and drain coordinator.
pub struct WsHub {
    registry: RwLock<HubRegistry>,
    global_buffer: GlobalWsSendBufferBytes,
    config_store: Option<Arc<RuntimeConfigStore>>,
    default_conn_cap_bytes: usize,
    clock: Arc<dyn Clock>,
    is_draining: AtomicBool,
    drain_tx: watch::Sender<bool>,
    in_flight_count: Arc<AtomicUsize>,
    in_flight_zero_notify: Arc<Notify>,
    connections_zero_notify: Arc<Notify>,
}

impl fmt::Debug for WsHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsHub")
            .field("active_connections", &self.active_connections())
            .field("global_buffer", &self.global_buffer)
            .field("is_draining", &self.is_draining())
            .field("in_flight_count", &self.in_flight_count())
            .finish_non_exhaustive()
    }
}

impl WsHub {
    /// Creates a new `WsHub` backed by an optional hot-reloadable [`RuntimeConfigStore`].
    #[must_use]
    pub fn new(config_store: Option<Arc<RuntimeConfigStore>>, clock: Arc<dyn Clock>) -> Self {
        let (conn_cap, global_cap, draining) = match config_store.as_ref() {
            Some(store) => {
                let snap = store.load();
                (
                    snap.ws_conn_send_cap_bytes,
                    snap.ws_global_send_cap_bytes,
                    snap.is_draining,
                )
            }
            None => (
                DEFAULT_CONN_SEND_CAP_BYTES,
                VPS_2GB_GLOBAL_SEND_CAP_BYTES,
                false,
            ),
        };
        Self::with_budgets(
            config_store,
            conn_cap,
            GlobalWsSendBufferBytes::new(global_cap),
            clock,
            draining,
        )
    }

    /// Creates a `WsHub` with explicit per-connection and global byte budgets (ideal for tests
    /// and VPS 2 GB / 4 GB profile selection).
    #[must_use]
    pub fn with_budgets(
        config_store: Option<Arc<RuntimeConfigStore>>,
        default_conn_cap_bytes: usize,
        global_buffer: GlobalWsSendBufferBytes,
        clock: Arc<dyn Clock>,
        initial_draining: bool,
    ) -> Self {
        let (drain_tx, _drain_rx) = watch::channel(initial_draining);
        Self {
            registry: RwLock::new(HubRegistry::default()),
            global_buffer,
            config_store,
            default_conn_cap_bytes,
            clock,
            is_draining: AtomicBool::new(initial_draining),
            drain_tx,
            in_flight_count: Arc::new(AtomicUsize::new(0)),
            in_flight_zero_notify: Arc::new(Notify::new()),
            connections_zero_notify: Arc::new(Notify::new()),
        }
    }

    /// Creates a default `WsHub` using [`SystemClock`] and VPS 2 GB caps (128 KiB/conn, 128 MiB global).
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::new(None, Arc::new(SystemClock))
    }

    /// Shared global send buffer tracker across all registered connections.
    #[must_use]
    pub const fn global_buffer(&self) -> &GlobalWsSendBufferBytes {
        &self.global_buffer
    }

    /// Current per-connection send cap in bytes (reads live `RuntimeConfigStore` if attached).
    #[must_use]
    pub fn conn_send_cap_bytes(&self) -> usize {
        self.config_store
            .as_ref()
            .map_or(self.default_conn_cap_bytes, |store| {
                store.load().ws_conn_send_cap_bytes
            })
    }

    /// Routes a [`BrokerEvent`] from `chat-sync-engine` to matching online WebSocket sessions.
    pub fn route_broker_event(
        &self,
        topic: BrokerTopic,
        event: BrokerEvent,
        recipient_users: &[Uuid],
    ) -> usize {
        match event {
            BrokerEvent::SessionRevoked(signal) => self.force_logout(
                signal.user_id,
                Some(signal.device_id),
                ErrorCode::SessionRevoked,
                signal.revoked_session_ver,
                signal.reason,
            ),
            other => {
                let Some((payload, priority)) = broker_event_to_wire_payload(other) else {
                    return 0;
                };
                match topic {
                    BrokerTopic::User(uid) => self.send_to_user(uid, &payload, priority),
                    BrokerTopic::Conversation(_) => {
                        self.broadcast_to_users(recipient_users, &payload, priority)
                    }
                    BrokerTopic::SessionRevocations => 0,
                }
            }
        }
    }

    /// Spawns a background task subscribing to [`BrokerTopic::SessionRevocations`] so any
    /// device/session revocation published by HTTP routes or `admin-cli` triggers `ForceLogout`.
    #[must_use]
    pub fn spawn_session_revocation_listener(
        self: &Arc<Self>,
        broker: Arc<dyn MessageBroker>,
    ) -> tokio::task::JoinHandle<()> {
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            let sub = match broker.subscribe(BrokerTopic::SessionRevocations).await {
                Ok(sub) => sub,
                Err(err) => {
                    warn!(
                        service = "gateway",
                        error_code = err.error_code().as_str(),
                        "failed to subscribe to BrokerTopic::SessionRevocations"
                    );
                    return;
                }
            };
            run_revocation_listener_loop(&hub, sub).await;
        })
    }
}

/// Converts a domain [`BrokerEvent`] into its Protobuf [`proto::WirePayload`] and queue priority.
#[must_use]
pub fn broker_event_to_wire_payload(
    event: BrokerEvent,
) -> Option<(proto::WirePayload, FramePriority)> {
    let (body, priority) = match event {
        BrokerEvent::MessageDelivered(item) => (
            wire_payload::Body::MessageDeliver(proto::MessageDeliver {
                message: Some(*item),
            }),
            FramePriority::Normal,
        ),
        BrokerEvent::MessageEdited(edited) => (
            wire_payload::Body::MessageEditedEvent(edited),
            FramePriority::Normal,
        ),
        BrokerEvent::MessageRevoked(revoked) => (
            wire_payload::Body::MessageRevokedEvent(revoked),
            FramePriority::Normal,
        ),
        BrokerEvent::ReadReceipt(receipt) => (
            wire_payload::Body::ReadReceiptBroadcast(receipt),
            FramePriority::Normal,
        ),
        BrokerEvent::ConversationUpdated(conv) => (
            wire_payload::Body::ConversationEvent(conv),
            FramePriority::Normal,
        ),
        BrokerEvent::UserBlockSynced(block) => (
            wire_payload::Body::UserBlockSyncEvent(block),
            FramePriority::Normal,
        ),
        BrokerEvent::Typing(typing) => (
            wire_payload::Body::TypingIndicator(typing),
            FramePriority::DroppableTyping,
        ),
        BrokerEvent::SessionRevoked(sig) => (
            wire_payload::Body::ForceLogout(proto::ForceLogout {
                code: ErrorCode::SessionRevoked.to_proto() as i32,
                revoked_session_ver: sig.revoked_session_ver,
                reason: sig.reason,
            }),
            FramePriority::Control,
        ),
    };
    Some((proto::WirePayload { body: Some(body) }, priority))
}

async fn run_revocation_listener_loop(hub: &WsHub, mut sub: BrokerSubscription) {
    let mut drain_rx = hub.subscribe_drain();
    loop {
        tokio::select! {
            biased;
            changed = drain_rx.changed() => {
                if changed.is_err() || *drain_rx.borrow() {
                    break;
                }
            }
            recv = sub.recv() => {
                match recv {
                    Ok(msg) => {
                        let _ = hub.route_broker_event(msg.topic, msg.event, &[]);
                    }
                    Err(BrokerRecvError::Lagged { skipped }) => {
                        warn!(
                            service = "gateway",
                            skipped,
                            "session revocation broker subscription lagged"
                        );
                    }
                    Err(BrokerRecvError::Closed) => break,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

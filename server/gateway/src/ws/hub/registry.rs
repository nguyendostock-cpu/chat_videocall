//! WebSocket connection registry and fanout delivery (`WP-03`).

use std::collections::{HashMap, HashSet};
use std::sync::{RwLockReadGuard, RwLockWriteGuard};

use bytes::Bytes;
use metrics::gauge;
use tokio::sync::watch;
use tracing::warn;
use uuid::Uuid;

use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;

use super::WsHub;
use crate::ws::codec::{self, is_typing_indicator};
use crate::ws::send_queue::{
    EnqueueError, EnqueueOutcome, FramePriority, OutboundFrame, WsSendQueueReceiver,
    WsSendQueueSender, ws_send_queue_clamped,
};

/// Metadata for a registered WebSocket session in [`WsHub`].
#[derive(Debug, Clone)]
pub struct RegisteredSessionInfo {
    pub conn_id: Uuid,
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub session_ver: u32,
    pub supports_zstd: bool,
}

/// Reason a session is instructed to close immediately from the hub side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForceCloseReason {
    /// Device or user session was revoked (`ForceLogout` deadline reached).
    ForceLogout { code: ErrorCode },
    /// Server graceful shutdown grace period elapsed.
    ShutdownDeadlineElapsed,
}

/// Handle returned to a WebSocket session when it registers with [`WsHub`].
#[derive(Debug)]
pub struct ConnectionRegistration {
    pub conn_id: Uuid,
    pub sender: WsSendQueueSender,
    pub receiver: WsSendQueueReceiver,
    pub force_close_rx: watch::Receiver<Option<ForceCloseReason>>,
    pub drain_rx: watch::Receiver<bool>,
}

#[derive(Debug, Clone)]
pub(super) struct ConnectionEntry {
    pub(super) info: RegisteredSessionInfo,
    pub(super) sender: WsSendQueueSender,
    pub(super) force_close_tx: watch::Sender<Option<ForceCloseReason>>,
}

#[derive(Debug, Default)]
pub(super) struct HubRegistry {
    pub(super) by_conn: HashMap<Uuid, ConnectionEntry>,
    pub(super) by_user: HashMap<Uuid, HashSet<Uuid>>,
}

impl WsHub {
    /// Total number of currently registered WebSocket connections.
    #[must_use]
    pub fn active_connections(&self) -> usize {
        self.read_registry().by_conn.len()
    }

    /// Number of currently active connections for `user_id`.
    #[must_use]
    pub fn active_user_connections(&self, user_id: Uuid) -> usize {
        self.read_registry()
            .by_user
            .get(&user_id)
            .map_or(0, HashSet::len)
    }

    /// Returns `true` when `(user_id, device_id)` has at least one active WebSocket session.
    #[must_use]
    pub fn is_device_online(&self, user_id: Uuid, device_id: Uuid) -> bool {
        let reg = self.read_registry();
        reg.by_user.get(&user_id).is_some_and(|conn_ids| {
            conn_ids.iter().any(|cid| {
                reg.by_conn
                    .get(cid)
                    .is_some_and(|entry| entry.info.device_id == device_id)
            })
        })
    }

    /// Registers an authenticated WebSocket session and creates its bounded byte-budgeted queue.
    #[must_use]
    pub fn register_connection(&self, info: RegisteredSessionInfo) -> ConnectionRegistration {
        let conn_id = info.conn_id;
        let user_id = info.user_id;
        let (sender, receiver) =
            ws_send_queue_clamped(self.conn_send_cap_bytes(), self.global_buffer.clone());
        let (force_close_tx, force_close_rx) = watch::channel(None);

        let total_conns = {
            let mut reg = self.write_registry();
            reg.by_conn.insert(
                conn_id,
                ConnectionEntry {
                    info,
                    sender: sender.clone(),
                    force_close_tx,
                },
            );
            reg.by_user.entry(user_id).or_default().insert(conn_id);
            reg.by_conn.len()
        };

        record_active_connections_gauge(total_conns);

        ConnectionRegistration {
            conn_id,
            sender,
            receiver,
            force_close_rx,
            drain_rx: self.drain_tx.subscribe(),
        }
    }

    /// Unregisters a disconnected or evicted session and cleans up empty user buckets.
    pub fn unregister_connection(&self, conn_id: Uuid) -> bool {
        let (removed, remaining_conns) = {
            let mut reg = self.write_registry();
            if let Some(entry) = reg.by_conn.remove(&conn_id) {
                entry.sender.close_immediately();
                if let Some(user_set) = reg.by_user.get_mut(&entry.info.user_id) {
                    user_set.remove(&conn_id);
                    if user_set.is_empty() {
                        reg.by_user.remove(&entry.info.user_id);
                    }
                }
                (true, reg.by_conn.len())
            } else {
                (false, reg.by_conn.len())
            }
        };

        if removed {
            record_active_connections_gauge(remaining_conns);
            if remaining_conns == 0 {
                self.connections_zero_notify.notify_waiters();
            }
        }
        removed
    }

    /// Encodes and enqueues `payload` onto every active session belonging to `user_id`.
    ///
    /// Slow consumers exceeding per-conn or global caps are immediately evicted and unregistered
    /// without blocking delivery to healthy sibling devices.
    pub fn send_to_user(
        &self,
        user_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        let targets = self.entries_for_user(user_id);
        self.deliver_to_entries(&targets, 0, payload, priority, false)
    }

    /// Encodes and enqueues `payload` onto all active sessions matching `(user_id, device_id)`.
    pub fn send_to_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        let targets: Vec<ConnectionEntry> = self
            .entries_for_user(user_id)
            .into_iter()
            .filter(|entry| entry.info.device_id == device_id)
            .collect();
        self.deliver_to_entries(&targets, 0, payload, priority, false)
    }

    /// Encodes and enqueues `payload` onto all active sessions belonging to `user_id`
    /// whose `device_id` differs from `exclude_device_id`.
    pub fn send_to_user_excluding_device(
        &self,
        user_id: Uuid,
        exclude_device_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        let targets: Vec<ConnectionEntry> = self
            .entries_for_user(user_id)
            .into_iter()
            .filter(|entry| entry.info.device_id != exclude_device_id)
            .collect();
        self.deliver_to_entries(&targets, 0, payload, priority, false)
    }

    /// Fanouts `payload` to all active sessions across `user_ids`.
    pub fn broadcast_to_users(
        &self,
        user_ids: &[Uuid],
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        let mut delivered = 0_usize;
        for &user_id in user_ids {
            delivered = delivered.saturating_add(self.send_to_user(user_id, payload, priority));
        }
        delivered
    }

    pub(super) fn deliver_to_entries(
        &self,
        entries: &[ConnectionEntry],
        correlation_id: u64,
        payload: &proto::WirePayload,
        priority: FramePriority,
        close_after_send: bool,
    ) -> usize {
        if entries.is_empty() {
            return 0;
        }
        let now_ms = self.clock.now_unix_millis();
        let effective_priority = if is_typing_indicator(payload) {
            FramePriority::DroppableTyping
        } else {
            priority
        };

        let mut encoded_plain: Option<Bytes> = None;
        let mut encoded_zstd: Option<Bytes> = None;
        let mut delivered = 0_usize;
        let mut evicted_conn_ids = Vec::new();

        for entry in entries {
            let cache = if entry.info.supports_zstd {
                &mut encoded_zstd
            } else {
                &mut encoded_plain
            };
            let Some(bytes) = encode_cached(
                cache,
                correlation_id,
                now_ms,
                payload,
                entry.info.supports_zstd,
            ) else {
                continue;
            };

            let frame = if close_after_send {
                OutboundFrame::control_and_close(bytes)
            } else {
                OutboundFrame::new(bytes, effective_priority)
            };

            match try_enqueue_entry(entry, frame) {
                EntryDelivery::Delivered => delivered = delivered.saturating_add(1),
                EntryDelivery::DroppedTyping => {}
                EntryDelivery::Evicted => evicted_conn_ids.push(entry.info.conn_id),
            }
        }

        for conn_id in evicted_conn_ids {
            self.unregister_connection(conn_id);
        }
        delivered
    }

    pub(super) fn entries_for_user(&self, user_id: Uuid) -> Vec<ConnectionEntry> {
        let reg = self.read_registry();
        let Some(conn_ids) = reg.by_user.get(&user_id) else {
            return Vec::new();
        };
        conn_ids
            .iter()
            .filter_map(|cid| reg.by_conn.get(cid).cloned())
            .collect()
    }

    pub(super) fn all_entries(&self) -> Vec<ConnectionEntry> {
        self.read_registry().by_conn.values().cloned().collect()
    }

    fn read_registry(&self) -> RwLockReadGuard<'_, HubRegistry> {
        match self.registry.read() {
            Ok(guard) => guard,
            Err(poisoned) => {
                warn!(
                    service = "gateway",
                    "ws_hub registry rwlock poisoned on read; recovering"
                );
                poisoned.into_inner()
            }
        }
    }

    fn write_registry(&self) -> RwLockWriteGuard<'_, HubRegistry> {
        match self.registry.write() {
            Ok(guard) => guard,
            Err(poisoned) => {
                warn!(
                    service = "gateway",
                    "ws_hub registry rwlock poisoned on write; recovering"
                );
                poisoned.into_inner()
            }
        }
    }
}

enum EntryDelivery {
    Delivered,
    DroppedTyping,
    Evicted,
}

fn try_enqueue_entry(entry: &ConnectionEntry, frame: OutboundFrame) -> EntryDelivery {
    match entry.sender.try_enqueue(frame) {
        Ok(EnqueueOutcome::Enqueued | EnqueueOutcome::EnqueuedAfterSheddingTyping { .. }) => {
            EntryDelivery::Delivered
        }
        Ok(EnqueueOutcome::DroppedIncomingTyping) => EntryDelivery::DroppedTyping,
        Err(err) => {
            log_slow_consumer_eviction(entry, err);
            EntryDelivery::Evicted
        }
    }
}

fn log_slow_consumer_eviction(entry: &ConnectionEntry, err: EnqueueError) {
    let (cap_bytes, attempted_bytes, msg) = match err {
        EnqueueError::SlowConsumerPerConnCap {
            conn_cap_bytes,
            attempted_bytes,
        } => (
            conn_cap_bytes,
            attempted_bytes,
            "evicting slow consumer after exceeding per-connection send cap",
        ),
        EnqueueError::SlowConsumerGlobalCap { global_cap_bytes } => (
            global_cap_bytes,
            0,
            "evicting slow consumer after exceeding global WS send buffer cap",
        ),
        EnqueueError::Closed => return,
    };
    warn!(
        service = "gateway",
        conn_id = %entry.info.conn_id,
        user_id = %entry.info.user_id,
        cap_bytes,
        attempted_bytes,
        "{msg}"
    );
}

fn encode_cached(
    cache: &mut Option<Bytes>,
    correlation_id: u64,
    now_ms: i64,
    payload: &proto::WirePayload,
    supports_zstd: bool,
) -> Option<Bytes> {
    if let Some(cached) = cache.as_ref() {
        return Some(cached.clone());
    }
    match codec::encode_envelope(correlation_id, now_ms, payload.clone(), supports_zstd) {
        Ok(bytes) => {
            *cache = Some(bytes.clone());
            Some(bytes)
        }
        Err(err) => {
            warn!(
                service = "gateway",
                error_code = err.error_code().as_str(),
                supports_zstd,
                "failed to encode outbound WS frame"
            );
            None
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn record_active_connections_gauge(count: usize) {
    gauge!("ws_active_connections").set(count as f64);
}

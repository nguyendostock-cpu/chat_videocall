//! WebSocket connection registry, fanout hub, `ForceLogout`, `ServerDraining` & broker bridge (`WP-03`).
//!
//! Coordinates:
//! - Active authenticated WebSocket sessions indexed by `conn_id` and `user_id`.
//! - Global byte-budgeted send buffers (`GlobalWsSendBufferBytes`) + automatic slow-consumer eviction.
//! - Immediate `ForceLogout` delivery by `user_id` or `(user_id, device_id)` with hard `<= 3s` close deadline.
//! - Graceful Shutdown (`US-040`, `system-architecture.md` §3.5): `ServerDraining` with jitter
//!   `1_000..=15_000 ms`, in-flight task tracking (`InFlightGuard`), and `30s` drain convergence.
//! - Event bus integration with `chat_sync_engine::broker::{MessageBroker, BrokerTopic, BrokerEvent}`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use metrics::{counter, gauge};
use tokio::sync::{Notify, watch};
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::{Clock, SystemClock};
use chat_common::config::RuntimeConfigStore;
use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::broker::{BrokerEvent, BrokerRecvError, BrokerTopic, MessageBroker};

use crate::ws::codec::{self, is_typing_indicator};
use crate::ws::send_queue::{
    DEFAULT_CONN_SEND_CAP_BYTES, EnqueueError, EnqueueOutcome, FramePriority,
    GlobalWsSendBufferBytes, OutboundFrame, VPS_2GB_GLOBAL_SEND_CAP_BYTES, WsSendQueueReceiver,
    WsSendQueueSender, ws_send_queue_clamped,
};

/// Minimum reconnect jitter broadcasted in `ServerDraining` (1,000 ms, `US-040`).
pub const MIN_DRAIN_JITTER_MS: u32 = 1_000;
/// Maximum reconnect jitter broadcasted in `ServerDraining` (15,000 ms, `US-040`).
pub const MAX_DRAIN_JITTER_MS: u32 = 15_000;
/// Default shutdown deadline advertised to clients in `ServerDraining` (25,000 ms).
pub const DEFAULT_SHUTDOWN_DEADLINE_MS: u32 = 25_000;
/// Default full graceful shutdown grace period (30 seconds, `US-040`).
pub const DEFAULT_GRACEFUL_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(30);
/// Hard upper bound to disconnect a session after `ForceLogout` (3 seconds, `US-002`/`ADR-004`).
pub const FORCE_LOGOUT_CLOSE_DEADLINE: Duration = Duration::from_secs(3);

/// Metadata for a registered WebSocket session in [`WsHub`].
#[derive(Debug, Clone)]
pub struct RegisteredSessionInfo {
    pub conn_id: Uuid,
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub session_ver: u32,
    pub supports_zstd: bool,
}

#[derive(Debug, Clone)]
struct ConnectionEntry {
    info: RegisteredSessionInfo,
    sender: WsSendQueueSender,
    force_close_tx: watch::Sender<Option<ForceCloseReason>>,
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

/// Outcome of broadcasting `ServerDraining` to all connected clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrainReport {
    pub notified_connections: usize,
    pub evicted_slow_connections: usize,
    pub jitter_min_ms: u32,
    pub jitter_max_ms: u32,
    pub shutdown_deadline_ms: u32,
}

/// Final summary returned by [`WsHub::graceful_shutdown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShutdownSummary {
    pub drain_report: DrainReport,
    pub in_flight_drained: bool,
    pub connections_drained_cleanly: bool,
    pub force_closed_connections: usize,
    pub remaining_global_buffer_bytes: usize,
}

/// RAII guard tracking an active in-flight request/dispatch inside a WebSocket session.
///
/// While at least one `InFlightGuard` is alive, [`WsHub::wait_in_flight_drained`] waits before
/// finalizing graceful shutdown so committed messages can flush their ACKs (`US-040`).
#[derive(Debug)]
pub struct InFlightGuard {
    in_flight_count: Arc<AtomicUsize>,
    zero_notify: Arc<Notify>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let prev = self.in_flight_count.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            self.zero_notify.notify_waiters();
        }
    }
}

#[derive(Debug, Default)]
struct HubRegistry {
    by_conn: HashMap<Uuid, ConnectionEntry>,
    by_user: HashMap<Uuid, HashSet<Uuid>>,
}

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

    /// Returns `true` when the gateway is draining for graceful shutdown.
    #[must_use]
    pub fn is_draining(&self) -> bool {
        if self.is_draining.load(Ordering::Acquire) {
            return true;
        }
        self.config_store
            .as_ref()
            .is_some_and(|store| store.load().is_draining)
    }

    /// Subscribes to the live drain flag signal.
    #[must_use]
    pub fn subscribe_drain(&self) -> watch::Receiver<bool> {
        self.drain_tx.subscribe()
    }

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

    /// Current count of in-flight WebSocket commands executing across all sessions.
    #[must_use]
    pub fn in_flight_count(&self) -> usize {
        self.in_flight_count.load(Ordering::Acquire)
    }

    /// Acquires an RAII [`InFlightGuard`] tracked by [`Self::graceful_shutdown`].
    #[must_use]
    pub fn track_in_flight(&self) -> InFlightGuard {
        self.in_flight_count.fetch_add(1, Ordering::AcqRel);
        InFlightGuard {
            in_flight_count: Arc::clone(&self.in_flight_count),
            zero_notify: Arc::clone(&self.in_flight_zero_notify),
        }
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

    /// Pushes `ForceLogout` to all sessions of `user_id` (optionally filtered to `device_id`)
    /// and schedules a hard disconnect deadline (`<= 3s`) so revoked sessions always close promptly.
    pub fn force_logout(
        &self,
        user_id: Uuid,
        device_id: Option<Uuid>,
        code: ErrorCode,
        revoked_session_ver: u32,
        reason: impl Into<String>,
    ) -> usize {
        self.force_logout_with_deadline(
            user_id,
            device_id,
            code,
            revoked_session_ver,
            reason,
            FORCE_LOGOUT_CLOSE_DEADLINE,
        )
    }

    /// Variant of [`Self::force_logout`] with configurable hard-close deadline (used in tests).
    pub fn force_logout_with_deadline(
        &self,
        user_id: Uuid,
        device_id: Option<Uuid>,
        code: ErrorCode,
        revoked_session_ver: u32,
        reason: impl Into<String>,
        close_deadline: Duration,
    ) -> usize {
        let reason_str = reason.into();
        let targets: Vec<ConnectionEntry> = self
            .entries_for_user(user_id)
            .into_iter()
            .filter(|entry| {
                device_id.is_none_or(|did| entry.info.device_id == did)
                    && (revoked_session_ver == 0 || entry.info.session_ver <= revoked_session_ver)
            })
            .collect();

        if targets.is_empty() {
            return 0;
        }

        let payload = proto::WirePayload {
            body: Some(wire_payload::Body::ForceLogout(proto::ForceLogout {
                code: code.to_proto() as i32,
                revoked_session_ver,
                reason: reason_str,
            })),
        };

        let delivered =
            self.deliver_to_entries(&targets, 0, &payload, FramePriority::Control, true);

        // Enforce hard <= 3s close deadline even if a client stops reading its TCP socket.
        for entry in targets {
            entry.sender.close_graceful();
            let force_close_tx = entry.force_close_tx;
            let sender = entry.sender;
            let conn_id = entry.info.conn_id;
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    tokio::time::sleep(close_deadline).await;
                    let _ = force_close_tx.send(Some(ForceCloseReason::ForceLogout { code }));
                    sender.close_immediately();
                    info!(
                        service = "gateway",
                        conn_id = %conn_id,
                        error_code = code.as_str(),
                        "enforced force_logout hard close deadline"
                    );
                });
            } else {
                let _ = force_close_tx.send(Some(ForceCloseReason::ForceLogout { code }));
            }
        }

        counter!("ws_force_logout_sent_total").increment(delivered as u64);
        delivered
    }

    /// Marks the gateway as draining and broadcasts `ServerDraining` with jitter `1_000..=15_000 ms`
    /// to every connected client to eliminate reconnect Thundering Herd (`US-040`).
    pub fn initiate_drain(
        &self,
        reason: impl Into<String>,
        jitter_min_ms: u32,
        jitter_max_ms: u32,
        shutdown_deadline_ms: u32,
    ) -> DrainReport {
        let clamped_min = jitter_min_ms.clamp(MIN_DRAIN_JITTER_MS, MAX_DRAIN_JITTER_MS);
        let clamped_max = jitter_max_ms
            .clamp(MIN_DRAIN_JITTER_MS, MAX_DRAIN_JITTER_MS)
            .max(clamped_min);

        self.is_draining.store(true, Ordering::Release);
        if let Some(store) = self.config_store.as_ref() {
            store.set_draining(true);
        }
        let _ = self.drain_tx.send(true);

        let payload = proto::WirePayload {
            body: Some(wire_payload::Body::ServerDraining(proto::ServerDraining {
                reconnect_jitter_min_ms: clamped_min,
                reconnect_jitter_max_ms: clamped_max,
                shutdown_deadline_ms,
                reason: reason.into(),
            })),
        };

        let all_entries = self.all_entries();
        let total = all_entries.len();
        let notified =
            self.deliver_to_entries(&all_entries, 0, &payload, FramePriority::Control, false);
        let evicted = total.saturating_sub(notified);

        info!(
            service = "gateway",
            notified_connections = notified,
            evicted_slow_connections = evicted,
            jitter_min_ms = clamped_min,
            jitter_max_ms = clamped_max,
            shutdown_deadline_ms,
            "initiated WebSocket server drain"
        );

        DrainReport {
            notified_connections: notified,
            evicted_slow_connections: evicted,
            jitter_min_ms: clamped_min,
            jitter_max_ms: clamped_max,
            shutdown_deadline_ms,
        }
    }

    /// Awaits until all tracked [`InFlightGuard`]s complete or `timeout` elapses.
    pub async fn wait_in_flight_drained(&self, timeout: Duration) -> bool {
        let wait_fut = async {
            loop {
                let notified = self.in_flight_zero_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.in_flight_count.load(Ordering::Acquire) == 0 {
                    return;
                }
                notified.await;
            }
        };
        tokio::time::timeout(timeout, wait_fut).await.is_ok()
    }

    /// Awaits until all active WebSocket connections unregister or `timeout` elapses.
    pub async fn wait_connections_closed(&self, timeout: Duration) -> bool {
        let wait_fut = async {
            loop {
                let notified = self.connections_zero_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.active_connections() == 0 {
                    return;
                }
                notified.await;
            }
        };
        tokio::time::timeout(timeout, wait_fut).await.is_ok()
    }

    /// Executes the full Graceful Shutdown flow (`system-architecture.md` §3.5, `US-040`):
    /// 1. Flip `is_draining = true` & broadcast `ServerDraining` (jitter `1_000..=15_000 ms`).
    /// 2. Wait for 100% of in-flight commands to complete within `grace_period`.
    /// 3. Wait for clients to disconnect cleanly within the remaining grace period.
    /// 4. Force-close any remaining stuck sockets and release all buffered bytes.
    pub async fn graceful_shutdown(
        &self,
        reason: impl Into<String>,
        grace_period: Duration,
    ) -> ShutdownSummary {
        let started = tokio::time::Instant::now();
        let deadline_ms = u32::try_from(grace_period.as_millis())
            .unwrap_or(DEFAULT_SHUTDOWN_DEADLINE_MS)
            .min(DEFAULT_SHUTDOWN_DEADLINE_MS);

        let drain_report = self.initiate_drain(
            reason,
            MIN_DRAIN_JITTER_MS,
            MAX_DRAIN_JITTER_MS,
            deadline_ms,
        );

        let in_flight_drained = self.wait_in_flight_drained(grace_period).await;
        let remaining_budget = grace_period.saturating_sub(started.elapsed());
        let connections_drained_cleanly = if remaining_budget.is_zero() {
            self.active_connections() == 0
        } else {
            self.wait_connections_closed(remaining_budget).await
        };

        let force_closed_connections = if connections_drained_cleanly {
            0
        } else {
            self.force_close_all_remaining()
        };

        ShutdownSummary {
            drain_report,
            in_flight_drained,
            connections_drained_cleanly,
            force_closed_connections,
            remaining_global_buffer_bytes: self.global_buffer.current_bytes(),
        }
    }

    /// Force-closes all remaining connections after the shutdown grace period expires.
    pub fn force_close_all_remaining(&self) -> usize {
        let remaining = self.all_entries();
        let count = remaining.len();
        for entry in remaining {
            let _ = entry
                .force_close_tx
                .send(Some(ForceCloseReason::ShutdownDeadlineElapsed));
            entry.sender.close_immediately();
            self.unregister_connection(entry.info.conn_id);
        }
        count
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
            let mut sub = match broker.subscribe(BrokerTopic::SessionRevocations).await {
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
        })
    }

    fn encode_cached(
        cache: &mut Option<bytes::Bytes>,
        correlation_id: u64,
        now_ms: i64,
        payload: &proto::WirePayload,
        supports_zstd: bool,
    ) -> Option<bytes::Bytes> {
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

    fn deliver_to_entries(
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

        let mut encoded_plain: Option<bytes::Bytes> = None;
        let mut encoded_zstd: Option<bytes::Bytes> = None;
        let mut delivered = 0_usize;
        let mut evicted_conn_ids = Vec::new();

        for entry in entries {
            let cache = if entry.info.supports_zstd {
                &mut encoded_zstd
            } else {
                &mut encoded_plain
            };
            let Some(bytes) = Self::encode_cached(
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

            match entry.sender.try_enqueue(frame) {
                Ok(
                    EnqueueOutcome::Enqueued | EnqueueOutcome::EnqueuedAfterSheddingTyping { .. },
                ) => {
                    delivered = delivered.saturating_add(1);
                }
                Ok(EnqueueOutcome::DroppedIncomingTyping) => {}
                Err(EnqueueError::SlowConsumerPerConnCap {
                    conn_cap_bytes,
                    attempted_bytes,
                }) => {
                    warn!(
                        service = "gateway",
                        conn_id = %entry.info.conn_id,
                        user_id = %entry.info.user_id,
                        conn_cap_bytes,
                        attempted_bytes,
                        "evicting slow consumer after exceeding per-connection send cap"
                    );
                    evicted_conn_ids.push(entry.info.conn_id);
                }
                Err(EnqueueError::SlowConsumerGlobalCap { global_cap_bytes }) => {
                    warn!(
                        service = "gateway",
                        conn_id = %entry.info.conn_id,
                        user_id = %entry.info.user_id,
                        global_cap_bytes,
                        "evicting slow consumer after exceeding global WS send buffer cap"
                    );
                    evicted_conn_ids.push(entry.info.conn_id);
                }
                Err(EnqueueError::Closed) => {
                    evicted_conn_ids.push(entry.info.conn_id);
                }
            }
        }

        for conn_id in evicted_conn_ids {
            self.unregister_connection(conn_id);
        }

        delivered
    }

    fn entries_for_user(&self, user_id: Uuid) -> Vec<ConnectionEntry> {
        let reg = self.read_registry();
        let Some(conn_ids) = reg.by_user.get(&user_id) else {
            return Vec::new();
        };
        conn_ids
            .iter()
            .filter_map(|cid| reg.by_conn.get(cid).cloned())
            .collect()
    }

    fn all_entries(&self) -> Vec<ConnectionEntry> {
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

/// Converts a domain [`BrokerEvent`] into its Protobuf [`proto::WirePayload`] and queue priority.
#[must_use]
pub fn broker_event_to_wire_payload(
    event: BrokerEvent,
) -> Option<(proto::WirePayload, FramePriority)> {
    match event {
        BrokerEvent::MessageDelivered(item) => Some((
            proto::WirePayload {
                body: Some(wire_payload::Body::MessageDeliver(proto::MessageDeliver {
                    message: Some(*item),
                })),
            },
            FramePriority::Normal,
        )),
        BrokerEvent::MessageEdited(edited) => Some((
            proto::WirePayload {
                body: Some(wire_payload::Body::MessageEditedEvent(edited)),
            },
            FramePriority::Normal,
        )),
        BrokerEvent::MessageRevoked(revoked) => Some((
            proto::WirePayload {
                body: Some(wire_payload::Body::MessageRevokedEvent(revoked)),
            },
            FramePriority::Normal,
        )),
        BrokerEvent::ReadReceipt(receipt) => Some((
            proto::WirePayload {
                body: Some(wire_payload::Body::ReadReceiptBroadcast(receipt)),
            },
            FramePriority::Normal,
        )),
        BrokerEvent::ConversationUpdated(conv) => Some((
            proto::WirePayload {
                body: Some(wire_payload::Body::ConversationEvent(conv)),
            },
            FramePriority::Normal,
        )),
        BrokerEvent::UserBlockSynced(block) => Some((
            proto::WirePayload {
                body: Some(wire_payload::Body::UserBlockSyncEvent(block)),
            },
            FramePriority::Normal,
        )),
        BrokerEvent::Typing(typing) => Some((
            proto::WirePayload {
                body: Some(wire_payload::Body::TypingIndicator(typing)),
            },
            FramePriority::DroppableTyping,
        )),
        BrokerEvent::SessionRevoked(sig) => Some((
            proto::WirePayload {
                body: Some(wire_payload::Body::ForceLogout(proto::ForceLogout {
                    code: ErrorCode::SessionRevoked.to_proto() as i32,
                    revoked_session_ver: sig.revoked_session_ver,
                    reason: sig.reason,
                })),
            },
            FramePriority::Control,
        )),
    }
}

#[allow(clippy::cast_precision_loss)]
fn record_active_connections_gauge(count: usize) {
    gauge!("ws_active_connections").set(count as f64);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use chrono::{TimeZone, Utc};
    use uuid::Uuid;

    use chat_common::clock::FixedClock;
    use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
    use chat_common::error::ErrorCode;
    use chat_proto::v1 as proto;
    use chat_proto::v1::wire_payload;
    use chat_sync_engine::broker::{
        BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _, SessionRevokedSignal,
    };

    use super::{
        ForceCloseReason, MAX_DRAIN_JITTER_MS, MIN_DRAIN_JITTER_MS, RegisteredSessionInfo, WsHub,
    };
    use crate::ws::codec;
    use crate::ws::send_queue::{FramePriority, GlobalWsSendBufferBytes};

    fn test_clock() -> Arc<FixedClock> {
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        Arc::new(FixedClock::new(start))
    }

    #[tokio::test]
    async fn force_logout_delivers_frame_and_triggers_hard_close_deadline() {
        // Arrange
        let hub = WsHub::new(None, test_clock());
        let user_id = Uuid::now_v7();
        let dev_target = Uuid::now_v7();
        let dev_other = Uuid::now_v7();

        let mut reg_target = hub.register_connection(RegisteredSessionInfo {
            conn_id: Uuid::now_v7(),
            user_id,
            device_id: dev_target,
            session_ver: 2,
            supports_zstd: true,
        });
        let mut reg_other = hub.register_connection(RegisteredSessionInfo {
            conn_id: Uuid::now_v7(),
            user_id,
            device_id: dev_other,
            session_ver: 1,
            supports_zstd: true,
        });

        // Act
        let count = hub.force_logout_with_deadline(
            user_id,
            Some(dev_target),
            ErrorCode::SessionRevoked,
            2,
            "DEVICE_REVOKED",
            Duration::from_millis(50),
        );
        let frame = reg_target
            .receiver
            .recv()
            .await
            .expect("target must receive ForceLogout frame");
        let decoded = codec::decode_envelope(&frame.bytes).expect("decode ForceLogout");

        // Wait for hard close signal
        reg_target
            .force_close_rx
            .changed()
            .await
            .expect("hard close signal fires");

        // Assert
        assert_eq!(count, 1);
        assert!(frame.close_after_send);
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::ForceLogout(ref fl))
                if fl.code == proto::ErrorCode::SessionRevoked as i32
                    && fl.revoked_session_ver == 2
        ));
        assert_eq!(
            *reg_target.force_close_rx.borrow(),
            Some(ForceCloseReason::ForceLogout {
                code: ErrorCode::SessionRevoked
            })
        );
        assert!(reg_other.receiver.try_recv().is_none());
    }

    #[tokio::test]
    async fn graceful_shutdown_broadcasts_draining_waits_for_in_flight_and_releases_bytes() {
        // Arrange
        let store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
        let hub = Arc::new(WsHub::new(Some(Arc::clone(&store)), test_clock()));
        let user_id = Uuid::now_v7();
        let mut reg = hub.register_connection(RegisteredSessionInfo {
            conn_id: Uuid::now_v7(),
            user_id,
            device_id: Uuid::now_v7(),
            session_ver: 1,
            supports_zstd: false,
        });
        let in_flight = hub.track_in_flight();

        // Spawn task to finish in-flight work and close connection cleanly after reading ServerDraining
        let hub_clone = Arc::clone(&hub);
        let conn_id = reg.conn_id;
        let client_task = tokio::spawn(async move {
            let drain_frame = reg
                .receiver
                .recv()
                .await
                .expect("client must receive ServerDraining");
            let decoded = codec::decode_envelope(&drain_frame.bytes).expect("decode draining");
            tokio::time::sleep(Duration::from_millis(20)).await;
            drop(in_flight);
            hub_clone.unregister_connection(conn_id);
            decoded
        });

        // Act
        let summary = hub
            .graceful_shutdown("SIGTERM_DEPLOY", Duration::from_secs(2))
            .await;
        let decoded = client_task.await.expect("client task finishes");

        // Assert
        assert!(store.load().is_draining);
        assert!(summary.in_flight_drained);
        assert!(summary.connections_drained_cleanly);
        assert_eq!(summary.force_closed_connections, 0);
        assert_eq!(summary.remaining_global_buffer_bytes, 0);
        assert_eq!(summary.drain_report.notified_connections, 1);
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::ServerDraining(ref sd))
                if sd.reconnect_jitter_min_ms == MIN_DRAIN_JITTER_MS
                    && sd.reconnect_jitter_max_ms == MAX_DRAIN_JITTER_MS
        ));
    }

    #[tokio::test]
    async fn broker_session_revocation_listener_pushes_force_logout_automatically() {
        // Arrange
        let hub = Arc::new(WsHub::new(None, test_clock()));
        let broker = Arc::new(InProcessBroker::default());
        let listener = hub.spawn_session_revocation_listener(
            Arc::clone(&broker) as Arc<dyn chat_sync_engine::broker::MessageBroker>
        );
        // Yield briefly so the background task subscribes before publish
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(15)).await;

        let user_id = Uuid::now_v7();
        let device_id = Uuid::now_v7();
        let mut reg = hub.register_connection(RegisteredSessionInfo {
            conn_id: Uuid::now_v7(),
            user_id,
            device_id,
            session_ver: 3,
            supports_zstd: true,
        });

        // Act
        broker
            .publish(
                BrokerTopic::SessionRevocations,
                BrokerEvent::SessionRevoked(SessionRevokedSignal {
                    user_id,
                    device_id,
                    revoked_session_ver: 3,
                    reason: "ADMIN_KICK".to_owned(),
                }),
            )
            .await
            .expect("publish revocation");

        let frame = tokio::time::timeout(Duration::from_secs(1), reg.receiver.recv())
            .await
            .expect("must not timeout")
            .expect("must receive ForceLogout frame");
        let decoded = codec::decode_envelope(&frame.bytes).expect("decode ForceLogout");

        // Assert
        assert!(frame.close_after_send);
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::ForceLogout(ref fl)) if fl.reason == "ADMIN_KICK"
        ));

        let _ = hub.initiate_drain("test_done", 1_000, 15_000, 5_000);
        let _ = tokio::time::timeout(Duration::from_secs(1), listener).await;
    }

    #[test]
    fn slow_consumer_eviction_via_hub_broadcast_unregisters_and_frees_global_bytes() {
        // Arrange: 64 KiB per-conn cap (min clamped)
        let global = GlobalWsSendBufferBytes::new(1024 * 1024);
        let hub = WsHub::with_budgets(None, 64 * 1024, global.clone(), test_clock(), false);
        let user_id = Uuid::now_v7();
        let _reg = hub.register_connection(RegisteredSessionInfo {
            conn_id: Uuid::now_v7(),
            user_id,
            device_id: Uuid::now_v7(),
            session_ver: 1,
            supports_zstd: false,
        });

        let payload = proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageRequest(
                proto::SendMessageRequest {
                    body_text: "X".repeat(24 * 1024),
                    ..proto::SendMessageRequest::default()
                },
            )),
        };

        // Act: 2 * 24 KiB = 48 KiB fits; 3rd * 24 KiB = 72 KiB > 64 KiB -> evicted!
        assert_eq!(
            hub.send_to_user(user_id, &payload, FramePriority::Normal),
            1
        );
        assert_eq!(
            hub.send_to_user(user_id, &payload, FramePriority::Normal),
            1
        );
        assert_eq!(hub.active_connections(), 1);
        assert!(global.current_bytes() > 48 * 1024);

        let third = hub.send_to_user(user_id, &payload, FramePriority::Normal);

        // Assert
        assert_eq!(third, 0);
        assert_eq!(hub.active_connections(), 0);
        assert_eq!(global.current_bytes(), 0);
    }
}

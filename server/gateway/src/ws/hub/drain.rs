//! `ForceLogout`, `ServerDraining`, in-flight tracking, and Graceful Shutdown (`US-040`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use metrics::counter;
use tokio::sync::{Notify, watch};
use tracing::info;
use uuid::Uuid;

use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use super::WsHub;
use super::registry::{ConnectionEntry, ForceCloseReason};
use crate::ws::send_queue::FramePriority;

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

impl WsHub {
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
                reason: reason.into(),
            })),
        };

        let delivered =
            self.deliver_to_entries(&targets, 0, &payload, FramePriority::Control, true);

        for entry in targets {
            schedule_force_close_deadline(entry, code, close_deadline);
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
        // Watch channel returns Err only when zero active drain subscribers exist.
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
            // Receiver may already be dropped if the session exited just before force-close.
            let _ = entry
                .force_close_tx
                .send(Some(ForceCloseReason::ShutdownDeadlineElapsed));
            entry.sender.close_immediately();
            self.unregister_connection(entry.info.conn_id);
        }
        count
    }
}

fn schedule_force_close_deadline(
    entry: ConnectionEntry,
    code: ErrorCode,
    close_deadline: Duration,
) {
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

//! Global & per-connection byte-budget tracking and typing-frame shedding state (`WP-03`, `US-039`).

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use bytes::Bytes;
use metrics::{counter, gauge};
use tokio::sync::Notify;
use tracing::warn;

/// Minimum recommended per-connection send buffer cap in production (64 KiB).
pub const MIN_CONN_SEND_CAP_BYTES: usize = 64 * 1024;
/// Default per-connection send buffer cap (128 KiB, `ADR-001`).
pub const DEFAULT_CONN_SEND_CAP_BYTES: usize = 128 * 1024;
/// Maximum recommended per-connection send buffer cap in production (128 KiB).
pub const MAX_CONN_SEND_CAP_BYTES: usize = 128 * 1024;
/// Default global WS send buffer cap for 2 GB VPS (128 MiB, `ADR-001`).
pub const VPS_2GB_GLOBAL_SEND_CAP_BYTES: usize = 128 * 1024 * 1024;
/// Default global WS send buffer cap for 4 GB VPS (256 MiB, `ADR-001`).
pub const VPS_4GB_GLOBAL_SEND_CAP_BYTES: usize = 256 * 1024 * 1024;

/// Scheduling & backpressure priority for an outbound WebSocket binary frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramePriority {
    /// Lifecycle / security control frames (`ServerHello`, `ForceLogout`, `ServerDraining`, `ErrorFrame`).
    Control,
    /// Standard messaging, sync, and call signaling frames.
    Normal,
    /// Ephemeral `TypingIndicator` frames: shed first when per-conn or global buffers fill up.
    DroppableTyping,
}

/// Encoded binary WebSocket frame queued for transmission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundFrame {
    pub bytes: Bytes,
    pub priority: FramePriority,
    /// When `true`, the session writer closes the WebSocket cleanly immediately after flushing
    /// this frame (used by `ForceLogout`).
    pub close_after_send: bool,
}

impl OutboundFrame {
    /// Creates a standard outbound frame.
    #[must_use]
    pub const fn new(bytes: Bytes, priority: FramePriority) -> Self {
        Self {
            bytes,
            priority,
            close_after_send: false,
        }
    }

    /// Creates a control frame that closes the WebSocket right after being flushed.
    #[must_use]
    pub const fn control_and_close(bytes: Bytes) -> Self {
        Self {
            bytes,
            priority: FramePriority::Control,
            close_after_send: true,
        }
    }
}

/// Shared atomic byte budget across all active WebSocket send queues (`ADR-001`, `US-039`).
#[derive(Clone)]
pub struct GlobalWsSendBufferBytes {
    current_bytes: Arc<AtomicUsize>,
    max_bytes: usize,
}

impl fmt::Debug for GlobalWsSendBufferBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GlobalWsSendBufferBytes")
            .field("current_bytes", &self.current_bytes())
            .field("max_bytes", &self.max_bytes)
            .finish()
    }
}

impl GlobalWsSendBufferBytes {
    /// Creates a new global WebSocket send buffer tracker with hard cap `max_bytes`.
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            current_bytes: Arc::new(AtomicUsize::new(0)),
            max_bytes,
        }
    }

    /// Creates a tracker wrapping an externally shared `Arc<AtomicUsize>`.
    #[must_use]
    pub const fn with_counter(current_bytes: Arc<AtomicUsize>, max_bytes: usize) -> Self {
        Self {
            current_bytes,
            max_bytes,
        }
    }

    /// Current total bytes buffered across all WebSocket connections.
    #[must_use]
    pub fn current_bytes(&self) -> usize {
        self.current_bytes.load(Ordering::Acquire)
    }

    /// Hard global byte ceiling (`128 MiB` on VPS 2 GB / `256 MiB` on VPS 4 GB).
    #[must_use]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Underlying atomic counter for Prometheus/OpenMetrics scraping or external inspection.
    #[must_use]
    pub fn counter(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.current_bytes)
    }

    /// Atomically reserves `bytes` if `current + bytes <= max_bytes`.
    pub(crate) fn try_reserve(&self, bytes: usize) -> bool {
        if bytes == 0 {
            return true;
        }
        let updated = self
            .current_bytes
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                let next = cur.checked_add(bytes)?;
                (next <= self.max_bytes).then_some(next)
            });
        match updated {
            Ok(prev) => {
                let next = prev.saturating_add(bytes);
                record_global_bytes_gauge(next);
                true
            }
            Err(_) => false,
        }
    }

    /// Atomically releases `bytes` back to the global budget.
    pub(crate) fn release(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let prev = self
            .current_bytes
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                Some(cur.saturating_sub(bytes))
            })
            .unwrap_or(0);
        record_global_bytes_gauge(prev.saturating_sub(bytes));
    }
}

/// Successful result of attempting to enqueue an outbound frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueOutcome {
    /// Frame was accepted without shedding any typing frames.
    Enqueued,
    /// Frame was accepted after evicting `dropped_typing_frames` queued `TypingIndicator` frames.
    EnqueuedAfterSheddingTyping { dropped_typing_frames: usize },
    /// Incoming `TypingIndicator` frame was silently shed to preserve connection headroom.
    DroppedIncomingTyping,
}

/// Reason a frame could not be enqueued onto a connection's bounded send queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueError {
    /// Queue was already closed (peer disconnected or previously evicted).
    Closed,
    /// Per-connection byte budget was exceeded even after shedding all queued `TypingIndicator`s.
    /// The queue has been closed and all buffered bytes released to `GlobalWsSendBufferBytes`.
    SlowConsumerPerConnCap {
        conn_cap_bytes: usize,
        attempted_bytes: usize,
    },
    /// Global WebSocket send buffer cap was exceeded; slow consumer evicted and bytes released.
    SlowConsumerGlobalCap { global_cap_bytes: usize },
}

#[derive(Debug)]
pub(super) struct QueueState {
    pub(super) frames: VecDeque<OutboundFrame>,
    pub(super) queued_bytes: usize,
    pub(super) closed: bool,
    pub(super) evicted_slow_consumer: bool,
    pub(super) dropped_typing_total: u64,
    pub(super) active_senders: usize,
}

pub(super) struct QueueInner {
    pub(super) state: Mutex<QueueState>,
    pub(super) notify: Notify,
    pub(super) conn_cap_bytes: usize,
    pub(super) global_budget: GlobalWsSendBufferBytes,
}

impl fmt::Debug for QueueInner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.lock_state();
        f.debug_struct("QueueInner")
            .field("queued_frames", &state.frames.len())
            .field("queued_bytes", &state.queued_bytes)
            .field("conn_cap_bytes", &self.conn_cap_bytes)
            .field("closed", &state.closed)
            .field("evicted_slow_consumer", &state.evicted_slow_consumer)
            .finish_non_exhaustive()
    }
}

impl QueueInner {
    pub(super) fn lock_state(&self) -> MutexGuard<'_, QueueState> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                warn!(
                    service = "gateway",
                    "ws_send_queue mutex poisoned; recovering inner state"
                );
                poisoned.into_inner()
            }
        }
    }

    pub(super) fn drain_all_locked(&self, state: &mut QueueState) -> usize {
        let released = state.queued_bytes;
        state.frames.clear();
        state.queued_bytes = 0;
        if released > 0 {
            self.global_budget.release(released);
        }
        released
    }

    /// Evicts queued `DroppableTyping` frames oldest-first until `target_free_bytes` are freed
    /// (or no typing frames remain), releasing their bytes back to `global_budget` immediately.
    pub(super) fn shed_queued_typing_locked(
        &self,
        state: &mut QueueState,
        target_free_bytes: usize,
    ) -> (usize, usize) {
        let mut freed_bytes = 0_usize;
        let mut dropped_count = 0_usize;

        let mut remaining = VecDeque::with_capacity(state.frames.len());
        while let Some(frame) = state.frames.pop_front() {
            if freed_bytes < target_free_bytes && frame.priority == FramePriority::DroppableTyping {
                let len = frame.bytes.len();
                freed_bytes = freed_bytes.saturating_add(len);
                dropped_count = dropped_count.saturating_add(1);
                state.queued_bytes = state.queued_bytes.saturating_sub(len);
                state.dropped_typing_total = state.dropped_typing_total.saturating_add(1);
            } else {
                remaining.push_back(frame);
            }
        }
        state.frames = remaining;

        if freed_bytes > 0 {
            self.global_budget.release(freed_bytes);
            counter!("ws_typing_frames_dropped_total").increment(dropped_count as u64);
        }
        (dropped_count, freed_bytes)
    }
}

impl Drop for QueueInner {
    fn drop(&mut self) {
        let mut state = self.lock_state();
        let _released = self.drain_all_locked(&mut state);
    }
}

#[allow(clippy::cast_precision_loss)]
fn record_global_bytes_gauge(bytes: usize) {
    gauge!("ws_global_send_buffer_bytes").set(bytes as f64);
}

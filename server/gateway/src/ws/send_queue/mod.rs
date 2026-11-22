//! Byte-budgeted bounded WebSocket send queue (`64–128 KiB/conn`) & global cap (`WP-03`, `US-039`).
//!
//! Guarantees:
//! - Zero unbounded channels (enforced at AST level by `clippy.toml`).
//! - Per-connection byte cap clamped to `64 KiB..=128 KiB` (customizable in tests).
//! - Shared atomic `GlobalWsSendBufferBytes` capped at `128 MiB` (VPS 2 GB) or `256 MiB` (VPS 4 GB).
//! - Priority shedding: `TypingIndicator` frames are dropped first before evicting a slow consumer.
//! - Exact byte accounting: every byte reserved in `GlobalWsSendBufferBytes` is released on pop,
//!   eviction, explicit close, OR `Drop` of the queue/receiver.

mod budget;

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex};

use metrics::counter;
use tokio::sync::Notify;

pub use budget::{
    DEFAULT_CONN_SEND_CAP_BYTES, EnqueueError, EnqueueOutcome, FramePriority,
    GlobalWsSendBufferBytes, MAX_CONN_SEND_CAP_BYTES, MIN_CONN_SEND_CAP_BYTES, OutboundFrame,
    VPS_2GB_GLOBAL_SEND_CAP_BYTES, VPS_4GB_GLOBAL_SEND_CAP_BYTES,
};
use budget::{QueueInner, QueueState};

/// Cloneable producer handle for a connection's byte-budgeted bounded send queue.
pub struct WsSendQueueSender {
    inner: Arc<QueueInner>,
}

impl fmt::Debug for WsSendQueueSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsSendQueueSender")
            .field("inner", &self.inner)
            .finish()
    }
}

impl Clone for WsSendQueueSender {
    fn clone(&self) -> Self {
        {
            let mut state = self.inner.lock_state();
            state.active_senders = state.active_senders.saturating_add(1);
        }
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl Drop for WsSendQueueSender {
    fn drop(&mut self) {
        let should_notify = {
            let mut state = self.inner.lock_state();
            state.active_senders = state.active_senders.saturating_sub(1);
            if state.active_senders == 0 {
                state.closed = true;
                true
            } else {
                false
            }
        };
        if should_notify {
            self.inner.notify.notify_one();
        }
    }
}

impl WsSendQueueSender {
    /// Enqueues an outbound frame while enforcing per-connection and global byte budgets.
    ///
    /// - Incoming `DroppableTyping` frames are shed instead of evicting the connection.
    /// - For `Normal`/`Control` frames, any buffered `DroppableTyping` frames are evicted first.
    /// - If per-connection or global caps are still exceeded, the queue is marked evicted,
    ///   all buffered bytes are immediately released to `GlobalWsSendBufferBytes`, and the
    ///   receiver is woken to disconnect the slow consumer.
    pub fn try_enqueue(&self, frame: OutboundFrame) -> Result<EnqueueOutcome, EnqueueError> {
        let frame_len = frame.bytes.len();
        let mut state = self.inner.lock_state();
        if state.closed {
            return Err(EnqueueError::Closed);
        }

        if frame.priority == FramePriority::DroppableTyping {
            return Ok(self.enqueue_typing_locked(&mut state, frame, frame_len));
        }

        let dropped_typing = self.make_room_for_conn_cap_locked(&mut state, frame_len)?;
        let dropped_for_global = self.reserve_global_or_evict_locked(&mut state, frame_len)?;

        state.queued_bytes = state.queued_bytes.saturating_add(frame_len);
        state.frames.push_back(frame);
        drop(state);
        self.inner.notify.notify_one();

        let total_dropped = dropped_typing.saturating_add(dropped_for_global);
        if total_dropped > 0 {
            Ok(EnqueueOutcome::EnqueuedAfterSheddingTyping {
                dropped_typing_frames: total_dropped,
            })
        } else {
            Ok(EnqueueOutcome::Enqueued)
        }
    }

    /// Gracefully closes the queue so already-buffered frames can flush before the writer exits.
    pub fn close_graceful(&self) {
        {
            let mut state = self.inner.lock_state();
            state.closed = true;
        }
        self.inner.notify.notify_one();
    }

    /// Immediately closes the queue, drops all un-sent frames and releases their bytes back to
    /// `GlobalWsSendBufferBytes`.
    pub fn close_immediately(&self) {
        {
            let mut state = self.inner.lock_state();
            state.closed = true;
            let _released = self.inner.drain_all_locked(&mut state);
        }
        self.inner.notify.notify_one();
    }

    /// Current bytes buffered in this connection's queue.
    #[must_use]
    pub fn queued_bytes(&self) -> usize {
        self.inner.lock_state().queued_bytes
    }

    /// Total `TypingIndicator` frames dropped on this connection.
    #[must_use]
    pub fn dropped_typing_total(&self) -> u64 {
        self.inner.lock_state().dropped_typing_total
    }

    /// Whether this queue has been closed or evicted.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inner.lock_state().closed
    }

    fn enqueue_typing_locked(
        &self,
        state: &mut QueueState,
        frame: OutboundFrame,
        frame_len: usize,
    ) -> EnqueueOutcome {
        if state.queued_bytes.saturating_add(frame_len) > self.inner.conn_cap_bytes
            || !self.inner.global_budget.try_reserve(frame_len)
        {
            state.dropped_typing_total = state.dropped_typing_total.saturating_add(1);
            counter!("ws_typing_frames_dropped_total").increment(1);
            return EnqueueOutcome::DroppedIncomingTyping;
        }
        state.queued_bytes = state.queued_bytes.saturating_add(frame_len);
        state.frames.push_back(frame);
        self.inner.notify.notify_one();
        EnqueueOutcome::Enqueued
    }

    fn make_room_for_conn_cap_locked(
        &self,
        state: &mut QueueState,
        frame_len: usize,
    ) -> Result<usize, EnqueueError> {
        let projected = state.queued_bytes.saturating_add(frame_len);
        if projected <= self.inner.conn_cap_bytes {
            return Ok(0);
        }

        let needed = projected.saturating_sub(self.inner.conn_cap_bytes);
        let (dropped_count, _freed) = self.inner.shed_queued_typing_locked(state, needed);
        let after_shed = state.queued_bytes.saturating_add(frame_len);
        if after_shed > self.inner.conn_cap_bytes {
            state.closed = true;
            state.evicted_slow_consumer = true;
            let _released = self.inner.drain_all_locked(state);
            counter!("ws_slow_consumer_evictions_total", "reason" => "per_conn_cap").increment(1);
            self.inner.notify.notify_one();
            return Err(EnqueueError::SlowConsumerPerConnCap {
                conn_cap_bytes: self.inner.conn_cap_bytes,
                attempted_bytes: after_shed,
            });
        }
        Ok(dropped_count)
    }

    fn reserve_global_or_evict_locked(
        &self,
        state: &mut QueueState,
        frame_len: usize,
    ) -> Result<usize, EnqueueError> {
        if self.inner.global_budget.try_reserve(frame_len) {
            return Ok(0);
        }

        // First attempt to free global headroom by shedding any buffered typing frames on this conn.
        let (dropped_count, freed_bytes) = self.inner.shed_queued_typing_locked(state, frame_len);
        if freed_bytes > 0 && self.inner.global_budget.try_reserve(frame_len) {
            return Ok(dropped_count);
        }

        state.closed = true;
        state.evicted_slow_consumer = true;
        let _released = self.inner.drain_all_locked(state);
        counter!("ws_slow_consumer_evictions_total", "reason" => "global_cap").increment(1);
        self.inner.notify.notify_one();
        Err(EnqueueError::SlowConsumerGlobalCap {
            global_cap_bytes: self.inner.global_budget.max_bytes(),
        })
    }
}

/// Exclusive consumer handle owned by the WebSocket session writer task.
pub struct WsSendQueueReceiver {
    inner: Arc<QueueInner>,
}

impl fmt::Debug for WsSendQueueReceiver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsSendQueueReceiver")
            .field("inner", &self.inner)
            .finish()
    }
}

impl Drop for WsSendQueueReceiver {
    fn drop(&mut self) {
        let mut state = self.inner.lock_state();
        state.closed = true;
        let _released = self.inner.drain_all_locked(&mut state);
    }
}

impl WsSendQueueReceiver {
    /// Awaits the next queued [`OutboundFrame`], releasing its byte budget on dequeue.
    ///
    /// Returns `None` once the queue is closed and drained (or immediately on eviction).
    pub async fn recv(&mut self) -> Option<OutboundFrame> {
        loop {
            let notified = self.inner.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            {
                let mut state = self.inner.lock_state();
                if let Some(frame) = state.frames.pop_front() {
                    let len = frame.bytes.len();
                    state.queued_bytes = state.queued_bytes.saturating_sub(len);
                    self.inner.global_budget.release(len);
                    return Some(frame);
                }
                if state.closed {
                    return None;
                }
            }

            notified.await;
        }
    }

    /// Non-blocking dequeue used for draining or unit testing.
    #[must_use]
    pub fn try_recv(&mut self) -> Option<OutboundFrame> {
        let mut state = self.inner.lock_state();
        let frame = state.frames.pop_front()?;
        let len = frame.bytes.len();
        state.queued_bytes = state.queued_bytes.saturating_sub(len);
        self.inner.global_budget.release(len);
        Some(frame)
    }

    /// Returns `true` if this queue was terminated due to slow-consumer backpressure.
    #[must_use]
    pub fn was_evicted_slow_consumer(&self) -> bool {
        self.inner.lock_state().evicted_slow_consumer
    }
}

/// Creates a bounded, byte-budgeted WebSocket send queue pair.
///
/// Production callers clamp `conn_cap_bytes` to `64 KiB..=128 KiB` via
/// [`ws_send_queue_clamped`]; this constructor allows arbitrary positive caps for unit tests.
#[must_use]
pub fn ws_send_queue(
    conn_cap_bytes: usize,
    global_budget: GlobalWsSendBufferBytes,
) -> (WsSendQueueSender, WsSendQueueReceiver) {
    let inner = Arc::new(QueueInner {
        state: Mutex::new(QueueState {
            frames: VecDeque::new(),
            queued_bytes: 0,
            closed: false,
            evicted_slow_consumer: false,
            dropped_typing_total: 0,
            active_senders: 1,
        }),
        notify: Notify::new(),
        conn_cap_bytes,
        global_budget,
    });
    (
        WsSendQueueSender {
            inner: Arc::clone(&inner),
        },
        WsSendQueueReceiver { inner },
    )
}

/// Creates a bounded WebSocket send queue with `conn_cap_bytes` clamped to `64 KiB..=128 KiB`.
#[must_use]
pub fn ws_send_queue_clamped(
    conn_cap_bytes: usize,
    global_budget: GlobalWsSendBufferBytes,
) -> (WsSendQueueSender, WsSendQueueReceiver) {
    let clamped = conn_cap_bytes.clamp(MIN_CONN_SEND_CAP_BYTES, MAX_CONN_SEND_CAP_BYTES);
    ws_send_queue(clamped, global_budget)
}

#[cfg(test)]
mod tests;

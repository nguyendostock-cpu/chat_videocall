//! Byte-budgeted bounded WebSocket send queue (`64–128 KiB/conn`) & global cap (`WP-03`, `US-039`).
//!
//! Guarantees:
//! - Zero unbounded channels (enforced at AST level by `clippy.toml`).
//! - Per-connection byte cap clamped to `64 KiB..=128 KiB` (customizable in tests).
//! - Shared atomic `GlobalWsSendBufferBytes` capped at `128 MiB` (VPS 2 GB) or `256 MiB` (VPS 4 GB).
//! - Priority shedding: `TypingIndicator` frames are dropped first before evicting a slow consumer.
//! - Exact byte accounting: every byte reserved in `GlobalWsSendBufferBytes` is released on pop,
//!   eviction, explicit close, OR `Drop` of the queue/receiver.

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

#[allow(clippy::cast_precision_loss)]
fn record_global_bytes_gauge(bytes: usize) {
    gauge!("ws_global_send_buffer_bytes").set(bytes as f64);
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
struct QueueState {
    frames: VecDeque<OutboundFrame>,
    queued_bytes: usize,
    closed: bool,
    evicted_slow_consumer: bool,
    dropped_typing_total: u64,
    active_senders: usize,
}

struct QueueInner {
    state: Mutex<QueueState>,
    notify: Notify,
    conn_cap_bytes: usize,
    global_budget: GlobalWsSendBufferBytes,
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
    fn lock_state(&self) -> MutexGuard<'_, QueueState> {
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

    fn drain_all_locked(&self, state: &mut QueueState) -> usize {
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
    fn shed_queued_typing_locked(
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
mod tests {
    use bytes::Bytes;

    use super::{
        DEFAULT_CONN_SEND_CAP_BYTES, EnqueueError, EnqueueOutcome, FramePriority,
        GlobalWsSendBufferBytes, OutboundFrame, VPS_2GB_GLOBAL_SEND_CAP_BYTES, ws_send_queue,
        ws_send_queue_clamped,
    };

    #[test]
    fn drop_receiver_releases_all_buffered_bytes_back_to_zero() {
        // Arrange
        let global = GlobalWsSendBufferBytes::new(VPS_2GB_GLOBAL_SEND_CAP_BYTES);
        let (tx, rx) = ws_send_queue_clamped(DEFAULT_CONN_SEND_CAP_BYTES, global.clone());
        let chunk = Bytes::from(vec![0xAB_u8; 32 * 1024]);

        // Act
        assert_eq!(
            tx.try_enqueue(OutboundFrame::new(chunk.clone(), FramePriority::Normal)),
            Ok(EnqueueOutcome::Enqueued)
        );
        assert_eq!(
            tx.try_enqueue(OutboundFrame::new(chunk, FramePriority::Normal)),
            Ok(EnqueueOutcome::Enqueued)
        );
        assert_eq!(global.current_bytes(), 64 * 1024);

        drop(rx);

        // Assert: even while `tx` is still alive, dropping receiver must release exact bytes to 0
        assert_eq!(global.current_bytes(), 0);
        assert_eq!(tx.queued_bytes(), 0);
        assert!(tx.is_closed());
        assert_eq!(
            tx.try_enqueue(OutboundFrame::new(
                Bytes::from_static(b"after-drop"),
                FramePriority::Normal
            )),
            Err(EnqueueError::Closed)
        );
    }

    #[test]
    fn typing_indicator_frames_are_shed_before_evicting_connection() {
        // Arrange: 64 KiB per-conn cap
        let global = GlobalWsSendBufferBytes::new(1024 * 1024);
        let (tx, mut rx) = ws_send_queue(64 * 1024, global.clone());

        // Fill 48 KiB with Normal + 16 KiB with DroppableTyping (exact 64 KiB)
        tx.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![1_u8; 48 * 1024]),
            FramePriority::Normal,
        ))
        .expect("normal frame fits");
        tx.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![2_u8; 8 * 1024]),
            FramePriority::DroppableTyping,
        ))
        .expect("typing 1 fits");
        tx.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![3_u8; 8 * 1024]),
            FramePriority::DroppableTyping,
        ))
        .expect("typing 2 fits");
        assert_eq!(global.current_bytes(), 64 * 1024);

        // Act 1: another incoming typing frame is dropped without closing the queue
        let incoming_typing = tx.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![4_u8; 1024]),
            FramePriority::DroppableTyping,
        ));

        // Act 2: an important Normal frame (12 KiB) sheds both queued TypingIndicator frames (16 KiB)
        let important = tx.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![5_u8; 12 * 1024]),
            FramePriority::Normal,
        ));

        // Assert
        assert_eq!(incoming_typing, Ok(EnqueueOutcome::DroppedIncomingTyping));
        assert_eq!(
            important,
            Ok(EnqueueOutcome::EnqueuedAfterSheddingTyping {
                dropped_typing_frames: 2
            })
        );
        assert!(!tx.is_closed());
        assert_eq!(global.current_bytes(), 60 * 1024);
        assert_eq!(tx.dropped_typing_total(), 3);

        // Drain both remaining normal frames and confirm global budget returns to 0
        let f1 = rx.try_recv().expect("first normal frame");
        let f2 = rx.try_recv().expect("second normal frame");
        assert_eq!(f1.bytes.len(), 48 * 1024);
        assert_eq!(f2.bytes.len(), 12 * 1024);
        assert!(rx.try_recv().is_none());
        assert_eq!(global.current_bytes(), 0);
    }

    #[tokio::test]
    async fn exceeding_per_conn_cap_evicts_slow_consumer_and_releases_bytes_to_zero() {
        // Arrange: 128 KiB per-conn cap
        let global = GlobalWsSendBufferBytes::new(VPS_2GB_GLOBAL_SEND_CAP_BYTES);
        let (tx, mut rx) = ws_send_queue_clamped(DEFAULT_CONN_SEND_CAP_BYTES, global.clone());

        tx.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![0x11_u8; 96 * 1024]),
            FramePriority::Normal,
        ))
        .expect("96 KiB fits");
        assert_eq!(global.current_bytes(), 96 * 1024);

        // Act: enqueue another 40 KiB -> exceeds 128 KiB with no typing frames to shed
        let err = tx.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![0x22_u8; 40 * 1024]),
            FramePriority::Normal,
        ));

        // Assert
        assert_eq!(
            err,
            Err(EnqueueError::SlowConsumerPerConnCap {
                conn_cap_bytes: DEFAULT_CONN_SEND_CAP_BYTES,
                attempted_bytes: 136 * 1024,
            })
        );
        assert_eq!(global.current_bytes(), 0);
        assert!(rx.was_evicted_slow_consumer());
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn exceeding_global_cap_evicts_slow_consumer_and_preserves_other_connections() {
        // Arrange: global cap 150 KiB across two connections (each 128 KiB cap)
        let global = GlobalWsSendBufferBytes::new(150 * 1024);
        let (tx_a, mut rx_a) = ws_send_queue(128 * 1024, global.clone());
        let (tx_b, mut rx_b) = ws_send_queue(128 * 1024, global.clone());

        tx_a.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![0xAA_u8; 100 * 1024]),
            FramePriority::Normal,
        ))
        .expect("conn A reserves 100 KiB");
        tx_b.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![0xBB_u8; 40 * 1024]),
            FramePriority::Normal,
        ))
        .expect("conn B reserves 40 KiB");
        assert_eq!(global.current_bytes(), 140 * 1024);

        // Act: pushing 20 KiB to conn B exceeds global 150 KiB cap (140 + 20 = 160 KiB)
        let err = tx_b.try_enqueue(OutboundFrame::new(
            Bytes::from(vec![0xCC_u8; 20 * 1024]),
            FramePriority::Normal,
        ));

        // Assert: conn B evicted & its 40 KiB released; conn A keeps its 100 KiB intact
        assert_eq!(
            err,
            Err(EnqueueError::SlowConsumerGlobalCap {
                global_cap_bytes: 150 * 1024,
            })
        );
        assert!(rx_b.was_evicted_slow_consumer());
        assert!(rx_b.recv().await.is_none());
        assert_eq!(global.current_bytes(), 100 * 1024);

        // Dequeue conn A -> global returns to 0
        let frame_a = rx_a.recv().await.expect("conn A frame intact");
        assert_eq!(frame_a.bytes.len(), 100 * 1024);
        assert_eq!(global.current_bytes(), 0);
    }
}

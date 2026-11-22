//! `BatchReadAck` coalescer (`50–150 ms` window, max `last_read_seq_id` per room/epoch) (`WP-07`).

use std::collections::BTreeMap;
use std::time::Duration;

use chat_proto::v1 as proto;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

/// Minimum allowed `BatchReadAck` coalescing window (`50 ms`, `US-013` AC#2).
pub const MIN_BATCH_WINDOW_MS: u64 = 50;

/// Default `BatchReadAck` coalescing window (`100 ms`).
pub const DEFAULT_BATCH_WINDOW_MS: u64 = 100;

/// Maximum allowed `BatchReadAck` coalescing window (`150 ms`, `US-013` AC#2).
pub const MAX_BATCH_WINDOW_MS: u64 = 150;

/// Default bounded input queue capacity for [`AsyncReadAckBatcher`].
const DEFAULT_BATCHER_CHANNEL_CAPACITY: usize = 256;

/// Pure coalescing state machine for `BatchReadAck`.
///
/// Tracks the highest `last_read_seq_id` per `(conversation_id, timeline_epoch)` and emits
/// cursors sorted ascending by `(conversation_id, timeline_epoch)` (matching `MED-G2-01`
/// server-side lock ordering).
#[derive(Debug, Clone)]
pub struct ReadAckBatcher {
    window: Duration,
    pending: BTreeMap<(String, u32), u64>,
}

impl Default for ReadAckBatcher {
    fn default() -> Self {
        Self::new(Duration::from_millis(DEFAULT_BATCH_WINDOW_MS))
    }
}

impl ReadAckBatcher {
    /// Creates a batcher whose flush window is clamped to `[50 ms, 150 ms]`.
    #[must_use]
    pub fn new(window: Duration) -> Self {
        let clamped_ms = window.as_millis().clamp(
            u128::from(MIN_BATCH_WINDOW_MS),
            u128::from(MAX_BATCH_WINDOW_MS),
        );
        let window_ms = u64::try_from(clamped_ms).unwrap_or(DEFAULT_BATCH_WINDOW_MS);
        Self {
            window: Duration::from_millis(window_ms),
            pending: BTreeMap::new(),
        }
    }

    /// Returns the configured coalescing window duration (`50..=150 ms`).
    #[must_use]
    pub const fn window(&self) -> Duration {
        self.window
    }

    /// Returns `true` when there are no buffered read cursors.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Returns the number of distinct `(conversation_id, timeline_epoch)` pairs pending flush.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Records a read cursor, keeping the maximum `last_read_seq_id` for `(conversation_id, epoch)`.
    pub fn record_read(
        &mut self,
        conversation_id: impl Into<String>,
        timeline_epoch: u32,
        last_read_seq_id: u64,
    ) {
        let key = (conversation_id.into(), timeline_epoch);
        self.pending
            .entry(key)
            .and_modify(|existing| {
                if last_read_seq_id > *existing {
                    *existing = last_read_seq_id;
                }
            })
            .or_insert(last_read_seq_id);
    }

    /// Drains all buffered cursors into a single deterministic `BatchReadAck` protobuf frame.
    ///
    /// Returns `None` if no cursors were buffered since the previous flush.
    #[must_use]
    pub fn take_batch(&mut self) -> Option<proto::BatchReadAck> {
        if self.pending.is_empty() {
            return None;
        }
        let entries = std::mem::take(&mut self.pending);
        let cursors = entries
            .into_iter()
            .map(
                |((conversation_id, timeline_epoch), last_read_seq_id)| proto::ReadCursor {
                    conversation_id,
                    timeline_epoch,
                    last_read_seq_id,
                },
            )
            .collect();
        Some(proto::BatchReadAck { cursors })
    }
}

enum BatcherInput {
    Record {
        conversation_id: String,
        timeline_epoch: u32,
        last_read_seq_id: u64,
    },
    FlushNow,
}

/// Async handle wrapping a background Tokio task that coalesces read ACKs over a `50–150 ms`
/// window and forwards each merged `BatchReadAck` onto a bounded `mpsc` output channel.
#[derive(Debug, Clone)]
pub struct AsyncReadAckBatcher {
    input_tx: mpsc::Sender<BatcherInput>,
    window: Duration,
}

impl AsyncReadAckBatcher {
    /// Spawns a bounded coalescing task forwarding merged `BatchReadAck` frames to `output_tx`.
    #[must_use]
    pub fn spawn(window: Duration, output_tx: mpsc::Sender<proto::BatchReadAck>) -> Self {
        let batcher = ReadAckBatcher::new(window);
        let actual_window = batcher.window();
        let (input_tx, input_rx) = mpsc::channel(DEFAULT_BATCHER_CHANNEL_CAPACITY);
        tokio::spawn(run_batcher_loop(batcher, input_rx, output_tx));
        Self {
            input_tx,
            window: actual_window,
        }
    }

    /// Returns the effective coalescing window (`50..=150 ms`).
    #[must_use]
    pub const fn window(&self) -> Duration {
        self.window
    }

    /// Enqueues a read cursor update into the bounded coalescer channel.
    pub async fn record_read(
        &self,
        conversation_id: impl Into<String>,
        timeline_epoch: u32,
        last_read_seq_id: u64,
    ) -> bool {
        self.input_tx
            .send(BatcherInput::Record {
                conversation_id: conversation_id.into(),
                timeline_epoch,
                last_read_seq_id,
            })
            .await
            .is_ok()
    }

    /// Forces an immediate flush of any buffered cursors (e.g. before app backgrounding).
    pub async fn flush_now(&self) -> bool {
        self.input_tx.send(BatcherInput::FlushNow).await.is_ok()
    }
}

async fn run_batcher_loop(
    mut batcher: ReadAckBatcher,
    mut input_rx: mpsc::Receiver<BatcherInput>,
    output_tx: mpsc::Sender<proto::BatchReadAck>,
) {
    let mut deadline: Option<Instant> = None;

    loop {
        let keep_running = match deadline {
            Some(flush_at) => {
                step_armed_window(
                    &mut batcher,
                    &mut input_rx,
                    &output_tx,
                    &mut deadline,
                    flush_at,
                )
                .await
            }
            None => step_idle_window(&mut batcher, &mut input_rx, &mut deadline).await,
        };
        if !keep_running {
            break;
        }
    }
}

async fn step_idle_window(
    batcher: &mut ReadAckBatcher,
    input_rx: &mut mpsc::Receiver<BatcherInput>,
    deadline: &mut Option<Instant>,
) -> bool {
    match input_rx.recv().await {
        Some(BatcherInput::Record {
            conversation_id,
            timeline_epoch,
            last_read_seq_id,
        }) => {
            batcher.record_read(conversation_id, timeline_epoch, last_read_seq_id);
            *deadline = Some(Instant::now() + batcher.window());
            true
        }
        Some(BatcherInput::FlushNow) => true,
        None => false,
    }
}

async fn step_armed_window(
    batcher: &mut ReadAckBatcher,
    input_rx: &mut mpsc::Receiver<BatcherInput>,
    output_tx: &mpsc::Sender<proto::BatchReadAck>,
    deadline: &mut Option<Instant>,
    flush_at: Instant,
) -> bool {
    tokio::select! {
        maybe_msg = input_rx.recv() => {
            match maybe_msg {
                Some(BatcherInput::Record { conversation_id, timeline_epoch, last_read_seq_id }) => {
                    batcher.record_read(conversation_id, timeline_epoch, last_read_seq_id);
                    true
                }
                Some(BatcherInput::FlushNow) => {
                    *deadline = None;
                    flush_batch(batcher, output_tx).await
                }
                None => {
                    let _ = flush_batch(batcher, output_tx).await;
                    false
                }
            }
        }
        () = sleep_until(flush_at) => {
            *deadline = None;
            flush_batch(batcher, output_tx).await
        }
    }
}

async fn flush_batch(
    batcher: &mut ReadAckBatcher,
    output_tx: &mpsc::Sender<proto::BatchReadAck>,
) -> bool {
    let Some(batch) = batcher.take_batch() else {
        return true;
    };
    output_tx.send(batch).await.is_ok()
}

#[cfg(test)]
#[path = "ack_batcher_tests.rs"]
mod tests;

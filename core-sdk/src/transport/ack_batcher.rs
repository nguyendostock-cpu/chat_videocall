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
        if let Some(flush_at) = deadline {
            tokio::select! {
                maybe_msg = input_rx.recv() => {
                    match maybe_msg {
                        Some(BatcherInput::Record { conversation_id, timeline_epoch, last_read_seq_id }) => {
                            batcher.record_read(conversation_id, timeline_epoch, last_read_seq_id);
                        }
                        Some(BatcherInput::FlushNow) => {
                            deadline = None;
                            if let Some(batch) = batcher.take_batch()
                                && output_tx.send(batch).await.is_err()
                            {
                                break;
                            }
                        }
                        None => {
                            if let Some(batch) = batcher.take_batch() {
                                let _ = output_tx.send(batch).await;
                            }
                            break;
                        }
                    }
                }
                () = sleep_until(flush_at) => {
                    deadline = None;
                    if let Some(batch) = batcher.take_batch()
                        && output_tx.send(batch).await.is_err()
                    {
                        break;
                    }
                }
            }
        } else {
            match input_rx.recv().await {
                Some(BatcherInput::Record {
                    conversation_id,
                    timeline_epoch,
                    last_read_seq_id,
                }) => {
                    batcher.record_read(conversation_id, timeline_epoch, last_read_seq_id);
                    deadline = Some(Instant::now() + batcher.window());
                }
                Some(BatcherInput::FlushNow) => {}
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::sync::mpsc;

    use super::{AsyncReadAckBatcher, MAX_BATCH_WINDOW_MS, MIN_BATCH_WINDOW_MS, ReadAckBatcher};

    #[test]
    fn batcher_keeps_max_seq_per_conversation_epoch_and_sorts_deterministically() {
        // Arrange
        let mut batcher = ReadAckBatcher::new(Duration::from_millis(10)); // clamped to 50ms
        let clamped_high = ReadAckBatcher::new(Duration::from_millis(500)); // clamped to 150ms

        // Act
        batcher.record_read("room-b", 1, 10);
        batcher.record_read("room-b", 1, 25);
        batcher.record_read("room-b", 1, 18); // older seq must not overwrite 25
        batcher.record_read("room-a", 1, 7);
        batcher.record_read("room-a", 2, 3); // distinct epoch preserved

        let batch = batcher.take_batch().expect("non-empty batch");

        // Assert
        assert_eq!(batcher.window(), Duration::from_millis(MIN_BATCH_WINDOW_MS));
        assert_eq!(
            clamped_high.window(),
            Duration::from_millis(MAX_BATCH_WINDOW_MS)
        );
        assert!(batcher.is_empty());
        assert_eq!(batch.cursors.len(), 3);
        assert_eq!(batch.cursors[0].conversation_id, "room-a");
        assert_eq!(batch.cursors[0].timeline_epoch, 1);
        assert_eq!(batch.cursors[0].last_read_seq_id, 7);
        assert_eq!(batch.cursors[1].conversation_id, "room-a");
        assert_eq!(batch.cursors[1].timeline_epoch, 2);
        assert_eq!(batch.cursors[1].last_read_seq_id, 3);
        assert_eq!(batch.cursors[2].conversation_id, "room-b");
        assert_eq!(batch.cursors[2].last_read_seq_id, 25);
    }

    #[tokio::test]
    async fn async_batcher_coalesces_burst_within_window_into_single_frame() {
        // Arrange
        let (out_tx, mut out_rx) = mpsc::channel(16);
        let handle = AsyncReadAckBatcher::spawn(Duration::from_millis(60), out_tx);

        // Act
        assert!(handle.record_read("conv-2", 1, 5).await);
        assert!(handle.record_read("conv-1", 1, 10).await);
        assert!(handle.record_read("conv-1", 1, 42).await);
        assert!(handle.record_read("conv-1", 1, 12).await);

        let batch = tokio::time::timeout(Duration::from_millis(400), out_rx.recv())
            .await
            .expect("must flush within timeout")
            .expect("batch must arrive");

        // Assert
        assert_eq!(batch.cursors.len(), 2);
        assert_eq!(batch.cursors[0].conversation_id, "conv-1");
        assert_eq!(batch.cursors[0].last_read_seq_id, 42);
        assert_eq!(batch.cursors[1].conversation_id, "conv-2");
        assert_eq!(batch.cursors[1].last_read_seq_id, 5);
    }
}

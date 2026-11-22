//! Unit tests for `ReadAckBatcher` and `AsyncReadAckBatcher` coalescing.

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

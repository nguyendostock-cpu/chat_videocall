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

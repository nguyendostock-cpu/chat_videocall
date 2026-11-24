use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::sync::Barrier;
use uuid::Uuid;

use chat_common::error::{AppError, ErrorCode};

use super::{RoomReadKey, RoomSnapshotCoalescer, SingleflightConfig};

#[tokio::test]
async fn singleflight_coalesces_500_concurrent_hot_room_reads_into_one_query() {
    // Arrange
    let coalescer = Arc::new(RoomSnapshotCoalescer::<Vec<i64>>::default());
    let key = RoomReadKey {
        conversation_id: Uuid::now_v7(),
        epoch: 1,
        from_seq: 100,
        limit: 50,
    };
    let db_calls = Arc::new(AtomicUsize::new(0));
    let start_barrier = Arc::new(Barrier::new(500));

    // Act: launch 500 concurrent requests for the exact same (conversation_id, epoch, from_seq, limit)
    let mut handles = Vec::with_capacity(500);
    for _ in 0..500 {
        let c = Arc::clone(&coalescer);
        let calls = Arc::clone(&db_calls);
        let barrier = Arc::clone(&start_barrier);
        handles.push(tokio::spawn(async move {
            barrier.wait().await;
            c.execute(key, move || async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(25)).await;
                Ok(vec![101, 102, 103])
            })
            .await
        }));
    }

    let mut leader_count = 0_usize;
    let mut follower_count = 0_usize;
    for handle in handles {
        let outcome = handle.await.unwrap().unwrap();
        assert_eq!(outcome.value, vec![101, 102, 103]);
        if outcome.coalesced {
            follower_count += 1;
        } else {
            leader_count += 1;
        }
    }

    // Assert: strictly 1 DB query for all 500 callers, entry released immediately
    assert_eq!(db_calls.load(Ordering::SeqCst), 1);
    assert_eq!(leader_count, 1);
    assert_eq!(follower_count, 499);
    assert_eq!(coalescer.in_flight_keys(), 0);

    // Subsequent call after completion executes a fresh query (no stale caching)
    let fresh = coalescer
        .execute(key, || async {
            db_calls.fetch_add(1, Ordering::SeqCst);
            Ok(vec![104])
        })
        .await
        .unwrap();
    assert!(!fresh.coalesced);
    assert_eq!(fresh.value, vec![104]);
    assert_eq!(db_calls.load(Ordering::SeqCst), 2);
    assert_eq!(coalescer.in_flight_keys(), 0);
}

#[tokio::test]
async fn singleflight_separates_distinct_keys_and_propagates_leader_errors() {
    // Arrange
    let coalescer = Arc::new(RoomSnapshotCoalescer::<String>::default());
    let key_a = RoomReadKey {
        conversation_id: Uuid::now_v7(),
        epoch: 1,
        from_seq: 0,
        limit: 20,
    };
    let key_b = RoomReadKey {
        conversation_id: key_a.conversation_id,
        epoch: 1,
        from_seq: 20,
        limit: 20,
    };
    let calls = Arc::new(AtomicUsize::new(0));

    // Act: distinct keys run independently
    let (res_a, res_b) = tokio::join!(
        coalescer.execute(key_a, || {
            let c = Arc::clone(&calls);
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok("page-a".to_owned())
            }
        }),
        coalescer.execute(key_b, || {
            let c = Arc::clone(&calls);
            async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok("page-b".to_owned())
            }
        }),
    );

    // Leader error propagates to followers and cleans up entry
    let barrier = Arc::new(Barrier::new(5));
    let mut err_handles = Vec::new();
    for _ in 0..5 {
        let c = Arc::clone(&coalescer);
        let b = Arc::clone(&barrier);
        err_handles.push(tokio::spawn(async move {
            b.wait().await;
            c.execute(key_a, || async {
                tokio::time::sleep(Duration::from_millis(15)).await;
                Err(AppError::NotFound)
            })
            .await
        }));
    }

    // Assert
    assert_eq!(res_a.unwrap().value, "page-a");
    assert_eq!(res_b.unwrap().value, "page-b");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    for h in err_handles {
        let err = h.await.unwrap().unwrap_err();
        assert_eq!(err.error_code(), ErrorCode::NotFound);
    }
    assert_eq!(coalescer.in_flight_keys(), 0);
}

#[tokio::test]
async fn singleflight_enforces_waiter_cap_and_timeout_cleanup() {
    // Arrange
    let coalescer = Arc::new(RoomSnapshotCoalescer::<u32>::new(SingleflightConfig {
        max_waiters_per_key: 16,
        max_in_flight_keys: 16,
        timeout: Duration::from_millis(80),
    }));
    let key = RoomReadKey {
        conversation_id: Uuid::now_v7(),
        epoch: 2,
        from_seq: 0,
        limit: 10,
    };

    // Act: leader hangs past timeout
    let timed_out = coalescer
        .execute(key, || async {
            tokio::time::sleep(Duration::from_millis(250)).await;
            Ok(42)
        })
        .await;

    // Assert
    assert_eq!(
        timed_out.unwrap_err().error_code(),
        ErrorCode::ServiceUnavailable
    );
    assert_eq!(coalescer.in_flight_keys(), 0);

    // Enforces max_waiters_per_key = 16 when 24 tasks arrive simultaneously
    let barrier = Arc::new(Barrier::new(24));
    let mut handles = Vec::new();
    for _ in 0..24 {
        let c = Arc::clone(&coalescer);
        let b = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            b.wait().await;
            c.execute(key, || async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                Ok(7)
            })
            .await
        }));
    }
    let mut rejected = 0_usize;
    let mut succeeded = 0_usize;
    for h in handles {
        match h.await.unwrap() {
            Ok(_) => succeeded += 1,
            Err(err) => {
                assert_eq!(err.error_code(), ErrorCode::ServiceUnavailable);
                rejected += 1;
            }
        }
    }
    assert_eq!(succeeded, 16);
    assert_eq!(rejected, 8);
    assert_eq!(coalescer.in_flight_keys(), 0);
}

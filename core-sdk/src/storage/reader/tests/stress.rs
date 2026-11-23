//! Concurrency stress test proving `SQLITE_BUSY = 0` with 5,000 batched writes & 4 readers.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tokio::task::JoinSet;

use crate::storage::{
    DeviceMemoryProfile, NewMessageRecord, PageDirection, SqliteReadOnlyPool, StorageError,
};

use super::fixtures::{open_test_storage, sample_conversation, sample_message};

struct ReaderStressCounters {
    done: Arc<AtomicBool>,
    busy_errors: Arc<AtomicUsize>,
    other_errors: Arc<AtomicUsize>,
    total_reads: Arc<AtomicUsize>,
}

impl ReaderStressCounters {
    fn new() -> Self {
        Self {
            done: Arc::new(AtomicBool::new(false)),
            busy_errors: Arc::new(AtomicUsize::new(0)),
            other_errors: Arc::new(AtomicUsize::new(0)),
            total_reads: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn clone_handles(&self) -> Self {
        Self {
            done: Arc::clone(&self.done),
            busy_errors: Arc::clone(&self.busy_errors),
            other_errors: Arc::clone(&self.other_errors),
            total_reads: Arc::clone(&self.total_reads),
        }
    }
}

#[tokio::test]
async fn stress_5000_batched_writes_with_4_concurrent_readers_zero_sqlite_busy() {
    // Arrange
    let (_dir, storage) = open_test_storage("stress_chat_core.db", DeviceMemoryProfile::Desktop, 4);
    storage
        .writer()
        .upsert_conversation(sample_conversation("conv-stress"))
        .await
        .expect("insert conversation");
    let counters = ReaderStressCounters::new();

    // Act: spawn 4 concurrent reader tasks + write 5,000 messages in chunks of 500
    let mut readers = JoinSet::new();
    for worker_idx in 0..4_usize {
        readers.spawn(run_concurrent_reader_loop(
            storage.reader().clone(),
            worker_idx,
            counters.clone_handles(),
        ));
    }

    let batch: Vec<NewMessageRecord> = (1..=5_000_i64)
        .map(|seq| {
            let body = if seq % 10 == 0 {
                format!("đồng bộ dữ liệu ĐỒNG HỒ số {seq}")
            } else {
                format!("Tin nhắn thông thường số {seq}")
            };
            sample_message("conv-stress", seq, &body)
        })
        .collect();
    let written = storage
        .writer()
        .upsert_messages_batch(batch)
        .await
        .expect("batch write 5000 messages must not fail");
    counters.done.store(true, Ordering::Release);
    while let Some(joined) = readers.join_next().await {
        joined.expect("reader task must not panic");
    }

    let final_hits = storage
        .reader()
        .search_messages_fts("dong ho", Some("conv-stress".to_owned()), 600, 0)
        .await
        .expect("final fts search");
    let maint = storage
        .writer()
        .run_idle_maintenance(200)
        .await
        .expect("idle maintenance");
    storage.writer().shutdown().await.expect("writer shutdown");

    // Assert
    assert_eq!(written, 5_000);
    assert_eq!(counters.busy_errors.load(Ordering::Acquire), 0);
    assert_eq!(counters.other_errors.load(Ordering::Acquire), 0);
    assert!(counters.total_reads.load(Ordering::Acquire) > 0);
    assert_eq!(final_hits.len(), 500);
    assert_eq!(maint.vacuum_pages_requested, 200);
}

async fn run_concurrent_reader_loop(
    reader: SqliteReadOnlyPool,
    worker_idx: usize,
    counters: ReaderStressCounters,
) {
    let query = if worker_idx.is_multiple_of(2) {
        "dong bo"
    } else {
        "dong ho"
    };
    while !counters.done.load(Ordering::Acquire) {
        let page_res = reader
            .get_messages_page("conv-stress", None, PageDirection::Older, 30)
            .await;
        let fts_res = reader
            .search_messages_fts(query, Some("conv-stress".to_owned()), 20, 0)
            .await;

        for res in [page_res.map(|_| ()), fts_res.map(|_| ())] {
            match res {
                Ok(()) => {
                    counters.total_reads.fetch_add(1, Ordering::Relaxed);
                }
                Err(StorageError::Sqlite(sql_err))
                    if matches!(
                        sql_err.sqlite_error_code(),
                        Some(
                            rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                        )
                    ) =>
                {
                    counters.busy_errors.fetch_add(1, Ordering::Relaxed);
                }
                Err(_) => {
                    counters.other_errors.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        tokio::task::yield_now().await;
    }
}

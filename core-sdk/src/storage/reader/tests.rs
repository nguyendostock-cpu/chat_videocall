//! Concurrency stress tests, `FTS5` search tests, pagination & outbox query tests for `reader/`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tempfile::tempdir;
use tokio::task::JoinSet;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord, NewOutboxItem, PageDirection, SqliteReadOnlyPool, StorageError,
};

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

fn sample_conversation(id: &str) -> ConversationRow {
    ConversationRow {
        id: id.to_owned(),
        conv_type: "DIRECT".to_owned(),
        title: Some("Phòng thử nghiệm".to_owned()),
        avatar_media_id: None,
        my_role: "OWNER".to_owned(),
        current_epoch: 1,
        server_head_seq: 0,
        last_read_seq_id: 0,
        unread_count: 0,
        muted_until_ms: None,
        last_message_preview: None,
        last_message_at_ms: Some(1_000),
        updated_at_ms: 1_000,
    }
}

fn sample_message(conv_id: &str, seq: i64, body: &str) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: Some(format!("srv-{conv_id}-{seq}")),
        client_msg_id: format!("cli-{conv_id}-{seq}"),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: 1,
        seq_id: Some(seq),
        seq_sub_order: 0,
        sender_id: "user-1".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(body.to_owned()),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: "SENT".to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms: 1_000 + seq,
    }
}

fn open_test_storage(
    file_name: &str,
    profile: DeviceMemoryProfile,
    pool_size: usize,
) -> (tempfile::TempDir, LocalStorage) {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join(file_name);
    let factory =
        DbConnectionFactory::new(DbConfig::new(&db_path, profile).with_reader_pool_size(pool_size));
    let storage = factory.open_storage().expect("open local storage");
    (dir, storage)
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

#[tokio::test]
async fn search_messages_fts_early_returns_empty_on_punctuation_and_hides_revoked() {
    // Arrange
    let (_dir, storage) = open_test_storage("fts_end_to_end.db", DeviceMemoryProfile::Mobile, 2);
    storage
        .writer()
        .upsert_conversation(sample_conversation("c1"))
        .await
        .expect("insert conv");
    storage
        .writer()
        .insert_message(sample_message("c1", 1, "đồng bộ dữ liệu ĐỒNG HỒ"))
        .await
        .expect("insert msg");

    // Act
    let punct_hits = storage
        .reader()
        .search_messages_fts("*** --- ???", None, 20, 0)
        .await
        .expect("punctuation-only query must return Ok(vec![])");
    let sync_term_hits = storage
        .reader()
        .search_messages_fts("dong bo", Some("c1".to_owned()), 20, 0)
        .await
        .expect("dong bo search");
    let clock_term_hits = storage
        .reader()
        .search_messages_fts("dong ho", Some("c1".to_owned()), 20, 0)
        .await
        .expect("dong ho search");
    let revoked = storage
        .writer()
        .revoke_message("c1", "srv-c1-1", 9_999)
        .await
        .expect("revoke msg");
    let after_revoke_hits = storage
        .reader()
        .search_messages_fts("dong bo", Some("c1".to_owned()), 20, 0)
        .await
        .expect("search after revoke");
    storage.writer().shutdown().await.expect("shutdown");

    // Assert
    assert!(punct_hits.is_empty());
    assert_eq!(sync_term_hits.len(), 1);
    assert_eq!(clock_term_hits.len(), 1);
    assert!(clock_term_hits[0].snippet_html.contains("<b>ĐỒNG</b>"));
    assert!(revoked);
    assert!(after_revoke_hits.is_empty());
}

async fn seed_paging_and_outbox_fixture(storage: &LocalStorage) {
    storage
        .writer()
        .upsert_conversation(sample_conversation("c1"))
        .await
        .expect("conv");
    let msgs: Vec<NewMessageRecord> = (1..=25_i64)
        .map(|seq| sample_message("c1", seq, &format!("msg {seq}")))
        .collect();
    storage
        .writer()
        .upsert_messages_batch(msgs)
        .await
        .expect("insert 25 msgs");

    let mut pending = sample_message("c1", 99, "pending text");
    pending.server_msg_id = None;
    pending.seq_id = None;
    pending.client_msg_id = "pending-1".to_owned();
    pending.send_status = "SENDING".to_owned();
    storage
        .writer()
        .insert_message(pending)
        .await
        .expect("insert pending");
    storage
        .writer()
        .enqueue_outbox(NewOutboxItem {
            client_msg_id: "pending-1".to_owned(),
            conversation_id: "c1".to_owned(),
            payload_type: "SEND_TEXT".to_owned(),
            payload_blob: vec![1, 2, 3],
            local_file_path: None,
            next_retry_at_ms: 500,
            created_at_ms: 500,
        })
        .await
        .expect("enqueue outbox");
}

#[tokio::test]
async fn pagination_jump_to_context_and_outbox_queries_work_accurately() {
    // Arrange
    let (_dir, storage) = open_test_storage("paging.db", DeviceMemoryProfile::Desktop, 2);
    seed_paging_and_outbox_fixture(&storage).await;

    // Act
    let page1 = storage
        .reader()
        .get_messages_page("c1", None, PageDirection::Older, 10)
        .await
        .expect("page 1");
    let cursor = page1
        .last()
        .and_then(crate::storage::MessageRow::cursor)
        .expect("cursor");
    let page2 = storage
        .reader()
        .get_messages_page("c1", Some(cursor), PageDirection::Older, 10)
        .await
        .expect("page 2");
    let target = storage
        .reader()
        .get_message_by_server_id("c1", "srv-c1-12")
        .await
        .expect("find target")
        .expect("target exists");
    let context = storage
        .reader()
        .jump_to_context("c1", target.local_rowid, 3)
        .await
        .expect("jump to context");
    let pending_rows = storage
        .reader()
        .get_pending_messages("c1")
        .await
        .expect("pending messages");
    let ready_outbox = storage
        .reader()
        .get_ready_outbox_items(1_000, 10)
        .await
        .expect("ready outbox");
    storage.writer().shutdown().await.expect("shutdown");

    // Assert
    assert_eq!(page1.len(), 10);
    assert_eq!((page1[0].seq_id, page1[9].seq_id), (Some(25), Some(16)));
    assert_eq!(page2.len(), 10);
    assert_eq!((page2[0].seq_id, page2[9].seq_id), (Some(15), Some(6)));
    assert_eq!(context.len(), 7);
    assert_eq!(
        (context[0].seq_id, context[3].seq_id, context[6].seq_id),
        (Some(9), Some(12), Some(15))
    );
    assert_eq!(pending_rows.len(), 1);
    assert_eq!(pending_rows[0].client_msg_id, "pending-1");
    assert_eq!(ready_outbox.len(), 1);
    assert_eq!(ready_outbox[0].client_msg_id, "pending-1");
}

async fn seed_two_room_fts_fixture(storage: &LocalStorage) {
    for conv_id in ["c1", "c2"] {
        storage
            .writer()
            .upsert_conversation(sample_conversation(conv_id))
            .await
            .expect("insert conv");
    }
    let batch: Vec<NewMessageRecord> = (1..=12_i64)
        .map(|seq| {
            let conv = if seq % 2 == 0 { "c2" } else { "c1" };
            sample_message(conv, seq, &format!("đồng bộ ĐỒNG HỒ bản ghi {seq}"))
        })
        .collect();
    storage
        .writer()
        .upsert_messages_batch(batch)
        .await
        .expect("seed 12 matching messages");
}

#[tokio::test]
async fn search_messages_fts_paginates_newest_first_without_duplicates_and_handles_zero_limit() {
    // Arrange
    let (_dir, storage) = open_test_storage("fts_paging.db", DeviceMemoryProfile::Desktop, 2);
    seed_two_room_fts_fixture(&storage).await;

    // Act
    let reader = storage.reader();
    let zero_limit = reader
        .search_messages_fts("dong ho", None, 0, 0)
        .await
        .expect("limit 0");
    let global_p1 = reader
        .search_messages_fts("dong ho", None, 5, 0)
        .await
        .expect("global page 1");
    let global_p2 = reader
        .search_messages_fts("dong ho", None, 5, 5)
        .await
        .expect("global page 2");
    let conv_hits = reader
        .search_messages_fts("dong ho", Some("c1".to_owned()), 10, 0)
        .await
        .expect("scoped c1 search");
    storage.writer().shutdown().await.expect("shutdown");

    // Assert
    assert!(zero_limit.is_empty());
    assert_eq!(
        (global_p1.len(), global_p2.len(), conv_hits.len()),
        (5, 5, 6)
    );
    assert!(
        global_p1
            .windows(2)
            .all(|w| w[0].local_rowid > w[1].local_rowid)
    );
    assert!(global_p1[4].local_rowid > global_p2[0].local_rowid);
    assert!(
        global_p1
            .iter()
            .all(|h| h.snippet_html.contains("<b>ĐỒNG</b>") && h.rank.is_finite())
    );
    assert!(conv_hits.iter().all(|h| h.conversation_id == "c1"));
}

#[tokio::test]
async fn search_messages_fts_query_plans_avoid_temp_btree_sort() {
    // Arrange
    let (_dir, storage) = open_test_storage("fts_eqp.db", DeviceMemoryProfile::Desktop, 1);

    // Act
    let (global_plan, conv_plan) = storage
        .reader()
        .execute(|conn| {
            let global_sql = format!(
                "EXPLAIN QUERY PLAN {}",
                super::search::SQL_SEARCH_FTS_GLOBAL
            );
            let conv_sql = format!(
                "EXPLAIN QUERY PLAN {}",
                super::search::SQL_SEARCH_FTS_IN_CONVERSATION
            );
            let mut g_stmt = conn.prepare(&global_sql)?;
            let g_rows: Vec<String> = g_stmt
                .query_map(rusqlite::params!["\"dong\"* \"ho\"*", 50_i64, 0_i64], |r| {
                    r.get(3)
                })?
                .collect::<Result<_, _>>()?;
            let mut c_stmt = conn.prepare(&conv_sql)?;
            let c_rows: Vec<String> = c_stmt
                .query_map(
                    rusqlite::params!["\"dong\"* \"ho\"*", "conv-1", 50_i64, 0_i64],
                    |r| r.get(3),
                )?
                .collect::<Result<_, _>>()?;
            Ok((g_rows, c_rows))
        })
        .await
        .expect("explain fts5 query plans");
    storage.writer().shutdown().await.expect("shutdown");

    // Assert: FTS5 must satisfy ORDER BY natively (no TEMP B-TREE) so snippet() runs only on <= LIMIT rows.
    assert!(
        global_plan.iter().all(|step| !step.contains("TEMP B-TREE")),
        "global FTS5 query must not use TEMP B-TREE: {global_plan:?}"
    );
    assert!(
        conv_plan.iter().all(|step| !step.contains("TEMP B-TREE")),
        "conversation FTS5 query must not use TEMP B-TREE: {conv_plan:?}"
    );
}

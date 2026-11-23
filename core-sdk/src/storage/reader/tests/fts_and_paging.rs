//! `FTS5` search, keyset timeline pagination, jump-to-context, outbox, and query-plan tests.

use crate::storage::{
    DeviceMemoryProfile, LocalStorage, MessageRow, NewMessageRecord, NewOutboxItem, PageDirection,
};

use super::super::search::{SQL_SEARCH_FTS_GLOBAL, SQL_SEARCH_FTS_IN_CONVERSATION};
use super::fixtures::{open_test_storage, sample_conversation, sample_message};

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
    let cursor = page1.last().and_then(MessageRow::cursor).expect("cursor");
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
            let global_sql = format!("EXPLAIN QUERY PLAN {SQL_SEARCH_FTS_GLOBAL}");
            let conv_sql = format!("EXPLAIN QUERY PLAN {SQL_SEARCH_FTS_IN_CONVERSATION}");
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

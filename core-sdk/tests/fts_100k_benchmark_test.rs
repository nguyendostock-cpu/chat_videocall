//! 100,000-message Vietnamese `FTS5` (`vi_norm`) latency & Cold-Start benchmark (`WP-11` Pillar 2).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::print_stdout
)]

use std::path::Path;
use std::time::Instant;

use tempfile::tempdir;

use core_sdk::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord, PageDirection,
};

const TOTAL_MESSAGES: i64 = 100_000;
const SEED_CHUNK_SIZE: i64 = 1_000;
const ROOM_COUNT: usize = 20;

fn build_conversation(idx: usize) -> ConversationRow {
    let ts = 1_700_000_000_000_i64 + i64::try_from(idx).unwrap_or(0) * 1_000;
    ConversationRow {
        id: format!("conv-bench-{idx:02}"),
        conv_type: if idx.is_multiple_of(3) {
            "GROUP"
        } else {
            "DIRECT"
        }
        .to_owned(),
        title: Some(format!("Phòng kỹ thuật số {idx:02}")),
        avatar_media_id: None,
        my_role: "OWNER".to_owned(),
        current_epoch: 1,
        server_head_seq: 5_000,
        last_read_seq_id: 4_995,
        unread_count: 5,
        muted_until_ms: None,
        last_message_preview: Some("Đồng bộ dữ liệu hoàn tất".to_owned()),
        last_message_at_ms: Some(ts),
        updated_at_ms: ts,
    }
}

fn build_vietnamese_body(global_idx: i64) -> String {
    match global_idx % 19 {
        0 => format!("đồng bộ dữ liệu ĐỒNG HỒ chính xác lần thứ {global_idx}"),
        1 => format!("Kiểm tra đường dẫn hệ thống đa nền tảng mã {global_idx}"),
        2 => format!("Tối ưu hiệu năng bộ nhớ trên máy chủ 2GB tin {global_idx}"),
        3 => format!("Báo cáo kiểm định bảo mật phiên đăng nhập số {global_idx}"),
        _ => format!("Trao đổi công việc hàng ngày giữa các thành viên nhóm {global_idx}"),
    }
}

fn build_message_record(global_idx: i64) -> NewMessageRecord {
    let room_idx = usize::try_from((global_idx - 1) % i64::try_from(ROOM_COUNT).unwrap()).unwrap();
    let seq_in_room = ((global_idx - 1) / i64::try_from(ROOM_COUNT).unwrap()) + 1;
    NewMessageRecord {
        server_msg_id: Some(format!("srv-100k-{global_idx}")),
        client_msg_id: format!("cli-100k-{global_idx}"),
        conversation_id: format!("conv-bench-{room_idx:02}"),
        timeline_epoch: 1,
        seq_id: Some(seq_in_room),
        seq_sub_order: 0,
        sender_id: "user-vn-1".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(build_vietnamese_body(global_idx)),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: "SENT".to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms: 1_700_000_000_000 + global_idx,
    }
}

async fn seed_100k_vietnamese_corpus(db_path: &Path) -> f64 {
    let start = Instant::now();
    let storage = DbConnectionFactory::new(
        DbConfig::new(db_path, DeviceMemoryProfile::Desktop).with_reader_pool_size(4),
    )
    .open_storage()
    .expect("open storage for seeding");

    for idx in 0..ROOM_COUNT {
        storage
            .writer()
            .upsert_conversation(build_conversation(idx))
            .await
            .expect("upsert conversation");
    }

    let mut start_id = 1_i64;
    while start_id <= TOTAL_MESSAGES {
        let end_id = (start_id + SEED_CHUNK_SIZE - 1).min(TOTAL_MESSAGES);
        let batch: Vec<NewMessageRecord> = (start_id..=end_id).map(build_message_record).collect();
        let written = storage
            .writer()
            .upsert_messages_batch(batch)
            .await
            .expect("batch insert 1000 rows");
        assert_eq!(written, usize::try_from(end_id - start_id + 1).unwrap());
        start_id = end_id + 1;
    }

    storage
        .writer()
        .run_idle_maintenance(0)
        .await
        .expect("checkpoint WAL before cold-start benchmark");
    storage.writer().shutdown().await.expect("shutdown writer");
    start.elapsed().as_secs_f64() * 1_000.0
}

async fn measure_cold_start_ms(db_path: &Path) -> (f64, LocalStorage) {
    let t0 = Instant::now();
    let storage = DbConnectionFactory::new(
        DbConfig::new(db_path, DeviceMemoryProfile::Desktop).with_reader_pool_size(4),
    )
    .open_storage()
    .expect("cold-start open_storage");
    let convs = storage
        .reader()
        .list_conversations(50, None)
        .await
        .expect("cold-start list_conversations");
    let first_page = storage
        .reader()
        .get_messages_page("conv-bench-00", None, PageDirection::Older, 50)
        .await
        .expect("cold-start get_messages_page");
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1_000.0;

    assert_eq!(convs.len(), ROOM_COUNT);
    assert_eq!(first_page.len(), 50);
    (elapsed_ms, storage)
}

fn percentile_ms(sorted: &[f64], pct: usize) -> f64 {
    assert!(!sorted.is_empty());
    let rank = (sorted.len() * pct).div_ceil(100).saturating_sub(1);
    sorted[rank.min(sorted.len() - 1)]
}

async fn run_100_fts_queries(storage: &LocalStorage) -> Vec<f64> {
    let queries = [
        ("dong bo", None),
        ("dong ho", None),
        ("ĐỒNG BỘ dữ liệu", Some("conv-bench-00")),
        ("duong dan he thong", None),
        ("hieu nang bo nho", Some("conv-bench-02")),
        ("\"dong\"* OR -ho", Some("conv-bench-00")),
    ];

    let mut samples_ms = Vec::with_capacity(120);
    for round in 0..120_usize {
        let (q, scope) = queries[round % queries.len()];
        let t0 = Instant::now();
        let hits = storage
            .reader()
            .search_messages_fts(q, scope.map(str::to_owned), 50, 0)
            .await
            .expect("fts5 100k search");
        let ms = t0.elapsed().as_secs_f64() * 1_000.0;
        assert_eq!(hits.len(), 50, "expected full page of 50 hits for '{q}'");
        samples_ms.push(ms);
    }
    samples_ms.sort_by(f64::total_cmp);
    samples_ms
}

async fn verify_edge_cases_on_100k_db(storage: &LocalStorage) {
    // 1. Punctuation-only query short-circuits without touching SQLite (`MED-G2-04`)
    let t_punct = Instant::now();
    let empty_hits = storage
        .reader()
        .search_messages_fts("*** --- ???", None, 50, 0)
        .await
        .expect("punctuation query must return Ok(vec![])");
    let punct_ms = t_punct.elapsed().as_secs_f64() * 1_000.0;
    assert!(empty_hits.is_empty());
    assert!(
        punct_ms < 5.0,
        "expected fast short-circuit, got {punct_ms:.3} ms"
    );

    // 2. Vietnamese d-stroke snippet preservation + Jump-to-Context bounded window
    let d_hits = storage
        .reader()
        .search_messages_fts("dong ho", Some("conv-bench-00".to_owned()), 5, 0)
        .await
        .expect("d-stroke search");
    assert!(!d_hits.is_empty());
    assert!(d_hits[0].snippet_html.contains("<b>ĐỒNG</b>"));

    let ctx = storage
        .reader()
        .jump_to_context("conv-bench-00", d_hits[0].local_rowid, 3)
        .await
        .expect("jump_to_context on 100k db");
    assert!(!ctx.is_empty() && ctx.len() <= 7);

    // 3. Revoking a matched message immediately removes it from FTS5 index
    let target_srv_id = d_hits[0].server_msg_id.clone().expect("server_msg_id");
    let revoked = storage
        .writer()
        .revoke_message("conv-bench-00", &target_srv_id, 1_700_999_999_000)
        .await
        .expect("revoke matched message");
    assert!(revoked);

    let post_revoke_hits = storage
        .reader()
        .search_messages_fts("dong ho", Some("conv-bench-00".to_owned()), 50, 0)
        .await
        .expect("search after revoke");
    assert!(
        post_revoke_hits
            .iter()
            .all(|h| h.server_msg_id.as_deref() != Some(target_srv_id.as_str()))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fts5_vi_norm_100k_messages_p95_latency_and_cold_start_meet_slo() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("chat_core_100k_bench.db");
    let seed_ms = seed_100k_vietnamese_corpus(&db_path).await;

    // Act
    let (cold_start_ms, storage) = measure_cold_start_ms(&db_path).await;
    let samples = run_100_fts_queries(&storage).await;
    verify_edge_cases_on_100k_db(&storage).await;
    storage.writer().shutdown().await.expect("shutdown");

    let p50_ms = percentile_ms(&samples, 50);
    let p95_ms = percentile_ms(&samples, 95);
    let p99_ms = percentile_ms(&samples, 99);
    let max_ms = *samples.last().unwrap();

    println!(
        "[QA_BENCH_100K] total_msgs={TOTAL_MESSAGES} seed_ms={seed_ms:.2} \
         cold_start_ms={cold_start_ms:.2} fts_p50_ms={p50_ms:.3} \
         fts_p95_ms={p95_ms:.3} fts_p99_ms={p99_ms:.3} fts_max_ms={max_ms:.3}"
    );

    // Assert (`NFR-01`, `US-008` AC#1 <= 800ms Desktop, `US-015` AC#1 P95 <= 30ms Desktop)
    assert!(
        cold_start_ms <= 800.0,
        "Cold-start {cold_start_ms:.2} ms exceeded 800 ms Desktop SLO"
    );
    let max_p95_ms = if cfg!(debug_assertions) { 60.0 } else { 30.0 };
    assert!(
        p95_ms <= max_p95_ms,
        "FTS5 100k P95 {p95_ms:.3} ms exceeded {max_p95_ms:.1} ms Desktop SLO"
    );
}

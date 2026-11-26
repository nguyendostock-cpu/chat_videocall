//! Phase 4 Integration Tests (`WP-33`, `US-031` AC#3, `US-032` AC#1–#3, `ADR-010`):
//! Encrypt-in-Place migration, `chat_chacha20_vfs`, `SQLite` `v2`, Low-Disk `< 50 MiB` LRU,
//! chunked AEAD local backup, and LAN QR TCP transfer resuming from `60%` + clean rollback.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::Path;

use rusqlite::{Connection, OpenFlags};
use tempfile::tempdir;

use core_sdk::backup_transfer::{
    BackupKdfParams, BackupTransferError, ExportedTombstone, LAN_TRANSFER_CHUNK_SIZE_BYTES,
    LanReceiveOptions, LanReceiveOutcome, LanTransferSender, QrPairingPayload,
    cancel_and_rollback_lan_transfer, export_encrypted_backup, import_encrypted_backup,
    load_checkpoint, receive_lan_transfer,
};
use core_sdk::secrets::SecretString;
use core_sdk::storage::{
    CURRENT_SCHEMA_VERSION, ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile,
    LOW_DISK_THRESHOLD_BYTES, LowDiskPolicy, MediaCacheRow, NewMessageRecord, StorageError,
    evict_lru_media_if_low_disk, keymeta_path_for,
};

fn key_hex(ch: char) -> SecretString {
    SecretString::new(std::iter::repeat_n(ch, 64).collect::<String>())
}

fn sample_conv(id: &str, title: &str) -> ConversationRow {
    ConversationRow {
        id: id.to_owned(),
        conv_type: "GROUP".to_owned(),
        title: Some(title.to_owned()),
        avatar_media_id: None,
        my_role: "OWNER".to_owned(),
        current_epoch: 1,
        server_head_seq: 100,
        last_read_seq_id: 100,
        unread_count: 0,
        muted_until_ms: None,
        last_message_preview: Some("đồng bộ dữ liệu".to_owned()),
        last_message_at_ms: Some(10_000),
        updated_at_ms: 10_000,
    }
}

fn sample_msg(conv_id: &str, seq: i64, body: &str) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: Some(format!("srv-{conv_id}-{seq}")),
        client_msg_id: format!("cli-{conv_id}-{seq}"),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: 1,
        seq_id: Some(seq),
        seq_sub_order: 0,
        sender_id: "user-a".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(body.to_owned()),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: "SENT".to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms: 10_000 + seq,
    }
}

async fn seed_db(
    factory: &DbConnectionFactory,
    conv_id: &str,
    count: i64,
    revoke_seq: Option<i64>,
) {
    let storage = factory.open_storage().expect("open storage");
    storage
        .writer()
        .upsert_conversation(sample_conv(conv_id, "Phòng đồng bộ"))
        .await
        .expect("conv");
    let batch: Vec<NewMessageRecord> = (1..=count)
        .map(|seq| {
            let body = if Some(seq) == revoke_seq {
                "tin nhắn đã thu hồi không được hiện trên máy B".to_owned()
            } else {
                format!("đồng bộ dữ liệu ĐỒNG HỒ lịch sử vượt TTL bản ghi thứ {seq}")
            };
            sample_msg(conv_id, seq, &body)
        })
        .collect();
    storage
        .writer()
        .upsert_messages_batch(batch)
        .await
        .expect("seed batch");
    storage.writer().shutdown().await.expect("shutdown");
}

fn enc_factory(path: &Path, profile: DeviceMemoryProfile, key_char: char) -> DbConnectionFactory {
    DbConnectionFactory::new(
        DbConfig::new(path, profile)
            .with_reader_pool_size(4)
            .with_encryption_key_hex(key_hex(key_char)),
    )
}

async fn assert_fts_counts(
    factory: &DbConnectionFactory,
    conv_id: &str,
    expected_ok: usize,
    expected_revoked: usize,
) {
    let storage = factory.open_storage().expect("open post");
    let ok_hits = storage
        .reader()
        .search_messages_fts("dong ho", Some(conv_id.to_owned()), 100, 0)
        .await
        .expect("fts ok");
    let revoked_hits = storage
        .reader()
        .search_messages_fts("da thu hoi", Some(conv_id.to_owned()), 10, 0)
        .await
        .expect("fts revoked");
    storage.writer().shutdown().await.expect("shutdown");
    assert_eq!(ok_hits.len(), expected_ok);
    assert_eq!(revoked_hits.len(), expected_revoked);
}

#[tokio::test]
async fn encrypt_in_place_migrates_plaintext_db_to_v2_and_blocks_plain_or_wrong_key_access() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("chat_core.db");
    let plain = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    seed_db(&plain, "conv-mig", 400, None).await;
    assert!(DbConnectionFactory::is_plaintext_sqlite_header(&db_path).expect("plain header"));

    // Act
    let factory = enc_factory(&db_path, DeviceMemoryProfile::Desktop, 'e');
    let storage = factory.open_storage().expect("encrypt-in-place migration");
    let hits = storage
        .reader()
        .search_messages_fts("dong ho", Some("conv-mig".to_owned()), 25, 0)
        .await
        .expect("fts5 vi_norm on encrypted db");
    let user_ver: u32 = storage
        .reader()
        .execute(|conn| Ok(conn.pragma_query_value(None, "user_version", |r| r.get(0))?))
        .await
        .expect("user_version");
    storage.writer().shutdown().await.expect("shutdown enc");

    // Assert
    assert!(!DbConnectionFactory::is_plaintext_sqlite_header(&db_path).expect("no plain header"));
    assert!(keymeta_path_for(&db_path).exists());
    assert_eq!(user_ver, CURRENT_SCHEMA_VERSION);
    assert_eq!(hits.len(), 25);
    assert!(hits[0].snippet_html.contains("<b>ĐỒNG</b>"));

    let raw_res = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| c.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get::<_, i64>(0)));
    assert!(raw_res.is_err());
    let wrong_res = enc_factory(&db_path, DeviceMemoryProfile::Desktop, 'f').open_writer();
    assert!(matches!(wrong_res, Err(StorageError::Encryption(_))));
}

async fn run_lan_round(
    sender: &LanTransferSender,
    dst: &DbConnectionFactory,
    qr: &QrPairingPayload,
    opts: &LanReceiveOptions,
) -> (core_sdk::backup_transfer::LanSendOutcome, LanReceiveOutcome) {
    let (s, r) = tokio::join!(
        sender.serve_next_connection(),
        receive_lan_transfer(dst, qr, opts)
    );
    (s.expect("send"), r.expect("recv"))
}

async fn verify_low_disk_eviction_on_encrypted_db(factory: &DbConnectionFactory, root: &Path) {
    let dst = factory.open_storage().expect("open dst");
    let cache_dir = root.join("media_cache");
    fs::create_dir_all(&cache_dir).expect("mkdir cache");
    let cached = cache_dir.join("temp_thumb.jpg");
    fs::write(&cached, vec![1_u8; 512 * 1024]).expect("write cache");
    let now_ms = 1_760_000_000_000_i64;
    dst.writer()
        .upsert_media_cache(MediaCacheRow {
            media_id: "m-evict".to_owned(),
            conversation_id: Some("c-rb".to_owned()),
            file_name: "temp_thumb.jpg".to_owned(),
            mime_type: "image/jpeg".to_owned(),
            size_bytes: 512 * 1024,
            width: Some(320),
            height: Some(240),
            local_path: Some(cached.to_string_lossy().into_owned()),
            download_status: "READY".to_owned(),
            last_accessed_at_ms: 1_000,
            media_kind: "IMAGE".to_owned(),
            expires_at_ms: Some(now_ms + 10 * 86_400_000),
            ..MediaCacheRow::default()
        })
        .await
        .expect("cache row");
    let warning = evict_lru_media_if_low_disk(
        &dst,
        &cache_dir,
        LOW_DISK_THRESHOLD_BYTES - 1024,
        LowDiskPolicy::default(),
        now_ms,
    )
    .await
    .expect("evict")
    .expect("warning");
    dst.writer().shutdown().await.expect("shutdown dst");
    assert_eq!(warning.evicted_entries, 1);
    assert!(!cached.exists());
}

#[tokio::test]
async fn lan_qr_transfer_resumes_from_60_percent_dedups_enforces_tombstone_and_reindexes_fts() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let f_a = enc_factory(
        &dir.path().join("dev_a.db"),
        DeviceMemoryProfile::Desktop,
        '1',
    );
    let f_b = enc_factory(
        &dir.path().join("dev_b.db"),
        DeviceMemoryProfile::Desktop,
        '2',
    );
    seed_db(&f_a, "c-lan", 180, Some(42)).await;
    seed_db(&f_b, "c-lan", 1, None).await;
    let sender = LanTransferSender::bind_and_prepare(&f_a, "127.0.0.1:0", 4096, 20_000)
        .await
        .expect("bind sender");
    let qr = QrPairingPayload::from_qr_uri(&sender.qr_payload().to_qr_uri().expect("uri"))
        .expect("parse qr");
    let sixty_pct = (qr.total_chunks * 60 / 100).max(1);
    assert!(qr.total_chunks >= 5);

    // Act 1: Transfer first 60% then disconnect at checkpoint
    let opts_1 = LanReceiveOptions {
        extra_tombstones: Vec::new(),
        max_chunks_this_attempt: Some(sixty_pct),
        now_ms: 21_000,
    };
    let (send1, recv1) = run_lan_round(&sender, &f_b, &qr, &opts_1).await;
    assert!(!send1.completed);
    assert!(matches!(
        recv1,
        LanReceiveOutcome::PausedAtCheckpoint { ref sas_code, completed_chunks, next_resume_chunk, .. }
            if sas_code == &send1.sas_code && completed_chunks == sixty_pct && next_resume_chunk == sixty_pct
    ));

    // Act 2: Resume strictly from 60% -> 100% with tombstone on #42
    let opts_2 = LanReceiveOptions {
        extra_tombstones: vec![ExportedTombstone {
            conversation_id: "c-lan".to_owned(),
            server_msg_id: Some("srv-c-lan-42".to_owned()),
            timeline_epoch: 1,
            seq_id: 42,
            revoked_at_ms: 55_000,
        }],
        max_chunks_this_attempt: None,
        now_ms: 22_000,
    };
    let (send2, recv2) = run_lan_round(&sender, &f_b, &qr, &opts_2).await;

    // Assert
    assert!(send2.completed && send2.resumed_from_chunk == sixty_pct);
    assert_eq!(send2.chunks_sent, qr.total_chunks - sixty_pct);
    assert!(matches!(
        recv2,
        LanReceiveOutcome::Completed { resumed_from_chunk, report, .. }
            if resumed_from_chunk == sixty_pct
                && report.messages_inserted == 179
                && report.messages_deduplicated == 1
                && report.tombstones_applied == 1
                && report.fts_reindexed
    ));
    assert_fts_counts(&f_b, "c-lan", 100, 0).await;
}

#[tokio::test]
async fn lan_rollback_encrypted_backup_and_low_disk_lru_preserve_db_integrity() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let f_src = enc_factory(
        &dir.path().join("src_rb.db"),
        DeviceMemoryProfile::Desktop,
        '3',
    );
    let f_dst = enc_factory(
        &dir.path().join("dst_rb.db"),
        DeviceMemoryProfile::Mobile,
        '4',
    );
    seed_db(&f_src, "c-rb", 80, None).await;

    // Act 1: Pause LAN transfer then rollback cleanly
    let sender = LanTransferSender::bind_and_prepare(
        &f_src,
        "127.0.0.1:0",
        LAN_TRANSFER_CHUNK_SIZE_BYTES,
        30_000,
    )
    .await
    .expect("bind");
    let qr = sender.qr_payload().clone();
    let pause = LanReceiveOptions {
        extra_tombstones: Vec::new(),
        max_chunks_this_attempt: Some(0),
        now_ms: 31_000,
    };
    let (_s, r) = run_lan_round(&sender, &f_dst, &qr, &pause).await;
    assert!(matches!(r, LanReceiveOutcome::PausedAtCheckpoint { .. }));
    cancel_and_rollback_lan_transfer(&f_dst, &qr.session_id, 32_000).expect("rollback");
    let cp = load_checkpoint(&f_dst.open_reader().expect("r"), &qr.session_id)
        .expect("cp")
        .expect("row");
    assert_eq!(cp.status, "CANCELED");

    // Act 2: Local 64 KiB AEAD backup + Low-Disk < 50 MiB LRU media eviction
    let (bak_path, pass) = (
        dir.path().join("archive.chbk"),
        SecretString::new("Backup-Pass-4!"),
    );
    export_encrypted_backup(
        &f_src,
        &bak_path,
        &pass,
        BackupKdfParams::lightweight_for_tests(),
        33_000,
    )
    .expect("export");
    let rep = import_encrypted_backup(&f_dst, &bak_path, &pass, &[]).expect("import");

    // Assert
    assert_eq!(rep.messages_inserted, 80);
    verify_low_disk_eviction_on_encrypted_db(&f_dst, dir.path()).await;
    assert_fts_counts(&f_dst, "c-rb", 80, 0).await;
    let traversal = cancel_and_rollback_lan_transfer(&f_dst, "../evil", 34_000);
    assert!(matches!(
        traversal,
        Err(BackupTransferError::InvalidInput(_))
    ));
    let mut bad_qr = qr;
    bad_qr.lan_addr = "8.8.8.8:9000".to_owned();
    let ssrf = receive_lan_transfer(&f_dst, &bad_qr, &pause).await;
    assert!(matches!(ssrf, Err(BackupTransferError::InvalidInput(_))));
}

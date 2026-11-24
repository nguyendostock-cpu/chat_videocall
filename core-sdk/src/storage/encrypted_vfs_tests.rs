//! Unit tests for Pure-Rust Encrypting `SQLite` VFS (`chat_chacha20_vfs`), byte-exact `ChaCha20`
//! seek, `.keymeta` AEAD verification, and 4-reader WAL concurrency (`WP-33`, `ADR-010`).

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rusqlite::{Connection, OpenFlags};
use tempfile::tempdir;
use tokio::task::JoinSet;

use crate::secrets::SecretString;
use crate::storage::vfs_crypto::{
    FileCipherKey, FileRole, MasterDbKey, keymeta_path_for, verify_keymeta, write_new_keymeta,
};
use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, NewMessageRecord,
    PageDirection, StorageError,
};

fn test_key_hex(byte_char: char) -> SecretString {
    SecretString::new(std::iter::repeat_n(byte_char, 64).collect::<String>())
}

fn sample_conv(id: &str) -> ConversationRow {
    ConversationRow {
        id: id.to_owned(),
        conv_type: "DIRECT".to_owned(),
        title: Some("Encrypted Room".to_owned()),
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

fn sample_msg(conv_id: &str, seq: i64, body: &str) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: Some(format!("srv-enc-{seq}")),
        client_msg_id: format!("cli-enc-{seq}"),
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

async fn seed_single_encrypted_msg(factory: &DbConnectionFactory) {
    let storage = factory.open_storage().expect("open encrypted storage");
    storage
        .writer()
        .upsert_conversation(sample_conv("c-sec"))
        .await
        .expect("upsert conv");
    storage
        .writer()
        .insert_message(sample_msg("c-sec", 1, "đồng bộ bí mật ĐỒNG HỒ"))
        .await
        .expect("insert msg");
    storage
        .writer()
        .run_idle_maintenance(0)
        .await
        .expect("checkpoint");
    storage.writer().shutdown().await.expect("shutdown");
}

#[test]
fn chacha20_seek_matches_byte_for_byte_across_partial_and_page_offsets() {
    // Arrange
    let master = MasterDbKey::from_hex(test_key_hex('a').expose()).expect("valid key");
    let salt = [7_u8; 16];
    let cipher = FileCipherKey::derive(&master, &salt, FileRole::MainDb).expect("derive");
    let full_plain: Vec<u8> = (0..8192_usize)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();

    // Act & Assert
    let mut encrypted = full_plain.clone();
    cipher.apply_xor(0, &mut encrypted);
    assert_ne!(encrypted, full_plain);

    for (offset, len) in [
        (0_usize, 16_usize),
        (0, 100),
        (24, 16),
        (63, 3),
        (64, 64),
        (65, 199),
        (4096, 4096),
        (4120, 97),
    ] {
        let mut slice = encrypted[offset..offset + len].to_vec();
        cipher.apply_xor(u64::try_from(offset).unwrap(), &mut slice);
        assert_eq!(slice, full_plain[offset..offset + len]);
    }
}

#[test]
fn keymeta_sidecar_authenticates_valid_key_and_rejects_wrong_key_or_tamper() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("meta_test.db");
    let key_ok = MasterDbKey::from_hex(test_key_hex('1').expose()).expect("key 1");
    let key_bad = MasterDbKey::from_hex(test_key_hex('2').expose()).expect("key 2");

    // Act
    let salt = write_new_keymeta(&db_path, &key_ok).expect("write keymeta");
    let verified_salt = verify_keymeta(&db_path, &key_ok).expect("verify ok");
    let wrong_res = verify_keymeta(&db_path, &key_bad);

    let meta_path = keymeta_path_for(&db_path);
    let mut bytes = fs::read(&meta_path).expect("read keymeta");
    bytes[70] ^= 0x01;
    fs::write(&meta_path, &bytes).expect("tamper keymeta");
    let tampered_res = verify_keymeta(&db_path, &key_ok);

    // Assert
    assert_eq!(verified_salt, salt);
    assert!(matches!(wrong_res, Err(StorageError::Encryption(_))));
    assert!(matches!(tampered_res, Err(StorageError::Encryption(_))));
}

#[tokio::test]
async fn encrypted_vfs_hides_sqlite_header_and_blocks_wrong_or_missing_key() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("secure_chat.db");
    let factory_a = DbConnectionFactory::new(
        DbConfig::new(&db_path, DeviceMemoryProfile::Desktop)
            .with_encryption_key_hex(test_key_hex('a')),
    );
    seed_single_encrypted_msg(&factory_a).await;

    // Act
    let raw_bytes = fs::read(&db_path).expect("read encrypted db");
    let is_plain = DbConnectionFactory::is_plaintext_sqlite_header(&db_path).expect("header check");
    let default_open = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| {
            c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            })
        });
    let no_key_res =
        DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop))
            .open_writer();
    let wrong_key_res = DbConnectionFactory::new(
        DbConfig::new(&db_path, DeviceMemoryProfile::Desktop)
            .with_encryption_key_hex(test_key_hex('b')),
    )
    .open_writer();

    let reopened = factory_a.open_storage().expect("reopen with valid key");
    let hits = reopened
        .reader()
        .search_messages_fts("dong ho", Some("c-sec".to_owned()), 10, 0)
        .await
        .expect("fts search");
    reopened.writer().shutdown().await.expect("shutdown");

    // Assert
    assert!(!is_plain);
    assert!(!raw_bytes.windows(6).any(|w| w == b"SQLite"));
    assert!(default_open.is_err());
    assert!(matches!(no_key_res, Err(StorageError::Encryption(_))));
    assert!(matches!(wrong_key_res, Err(StorageError::Encryption(_))));
    assert_eq!(hits.len(), 1);
    assert!(hits[0].snippet_html.contains("<b>ĐỒNG</b>"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encrypted_vfs_4_concurrent_readers_and_writer_achieve_zero_sqlite_busy() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let factory = DbConnectionFactory::new(
        DbConfig::new(
            dir.path().join("enc_stress.db"),
            DeviceMemoryProfile::Desktop,
        )
        .with_reader_pool_size(4)
        .with_encryption_key_hex(test_key_hex('c')),
    );
    let storage = factory.open_storage().expect("open encrypted storage");
    storage
        .writer()
        .upsert_conversation(sample_conv("c-wal"))
        .await
        .expect("upsert conv");
    let (done, busy_count, ok_reads) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
    );

    // Act
    let mut readers = JoinSet::new();
    for _ in 0..4_usize {
        let (pool, d, b, ok) = (
            storage.reader().clone(),
            Arc::clone(&done),
            Arc::clone(&busy_count),
            Arc::clone(&ok_reads),
        );
        readers.spawn(async move {
            while !d.load(Ordering::Acquire) {
                let r1 = pool
                    .get_messages_page("c-wal", None, PageDirection::Older, 20)
                    .await;
                let r2 = pool
                    .search_messages_fts("dong bo", Some("c-wal".to_owned()), 10, 0)
                    .await;
                for res in [r1.map(|_| ()), r2.map(|_| ())] {
                    let counter = if res.is_ok() { &ok } else { &b };
                    counter.fetch_add(1, Ordering::Relaxed);
                }
                tokio::task::yield_now().await;
            }
        });
    }

    let batch: Vec<NewMessageRecord> = (1..=1_500_i64)
        .map(|seq| sample_msg("c-wal", seq, &format!("đồng bộ tin nhắn mã hóa #{seq}")))
        .collect();
    let written = storage
        .writer()
        .upsert_messages_batch(batch)
        .await
        .expect("batch write");
    done.store(true, Ordering::Release);
    while let Some(j) = readers.join_next().await {
        j.expect("reader task");
    }
    storage.writer().shutdown().await.expect("shutdown");

    // Assert
    assert_eq!(written, 1_500);
    assert_eq!(busy_count.load(Ordering::Acquire), 0);
    assert!(ok_reads.load(Ordering::Acquire) > 0);
}

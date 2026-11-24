//! Unit tests for AEAD Local Backup (`Argon2id` + `64 KiB` chunks + `SHA-256`),
//! QR/X25519/SAS cryptography, deduplicating merge, `RevocationTombstone`, and `FTS5` rebuild.

use std::fs;

use tempfile::tempdir;

use crate::secrets::SecretString;
use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, NewMessageRecord,
};

use super::{
    BackupKdfParams, BackupTransferError, EphemeralKeyPair, ExportedTombstone, LanSessionKeys,
    QrPairingPayload, export_encrypted_backup, import_encrypted_backup,
};

fn sample_conv(id: &str) -> ConversationRow {
    ConversationRow {
        id: id.to_owned(),
        conv_type: "GROUP".to_owned(),
        title: Some("Backup Room".to_owned()),
        avatar_media_id: None,
        my_role: "OWNER".to_owned(),
        current_epoch: 1,
        server_head_seq: 10,
        last_read_seq_id: 10,
        unread_count: 0,
        muted_until_ms: None,
        last_message_preview: None,
        last_message_at_ms: Some(2_000),
        updated_at_ms: 2_000,
    }
}

fn sample_msg(conv_id: &str, seq: i64, body: &str) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: Some(format!("srv-bk-{seq}")),
        client_msg_id: format!("cli-bk-{seq}"),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: 1,
        seq_id: Some(seq),
        seq_sub_order: 0,
        sender_id: "u-alice".to_owned(),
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

async fn seed_backup_pair(src_factory: &DbConnectionFactory, dst_factory: &DbConnectionFactory) {
    let src = src_factory.open_storage().expect("open src");
    src.writer()
        .upsert_conversation(sample_conv("c-bk"))
        .await
        .expect("conv");
    let batch: Vec<NewMessageRecord> = (1..=350_i64)
        .map(|seq| {
            let body = if seq == 10 {
                "đồng hồ thu hồi phải ẩn khỏi FTS5".to_owned()
            } else {
                format!("đồng bộ dữ liệu lịch sử vượt TTL bản ghi thứ {seq} với nội dung dài để vượt ngưỡng 64 KiB")
            };
            sample_msg("c-bk", seq, &body)
        })
        .collect();
    src.writer()
        .upsert_messages_batch(batch)
        .await
        .expect("seed src");
    src.writer().shutdown().await.expect("shutdown src");

    let dst = dst_factory.open_storage().expect("open dst");
    dst.writer()
        .upsert_conversation(sample_conv("c-bk"))
        .await
        .expect("conv dst");
    dst.writer()
        .insert_message(sample_msg("c-bk", 1, "already on device B"))
        .await
        .expect("preseed msg 1");
    dst.writer().shutdown().await.expect("shutdown dst pre");
}

#[test]
fn lan_qr_uri_and_x25519_sas_aead_roundtrip_match_on_both_peers() {
    // Arrange
    let (alice, bob) = (
        EphemeralKeyPair::generate().expect("alice kp"),
        EphemeralKeyPair::generate().expect("bob kp"),
    );
    let nonce = [0x42_u8; 16];
    let qr = QrPairingPayload {
        version: 1,
        session_id: "lan-test-01".to_owned(),
        lan_addr: "127.0.0.1:45555".to_owned(),
        sender_x25519_pub_hex: hex::encode(alice.public_bytes()),
        session_nonce_hex: hex::encode(nonce),
        chunk_size_bytes: 65_536,
        total_chunks: 4,
        total_bytes: 200_000,
        archive_sha256_hex: "aa".repeat(32),
    };

    // Act
    let parsed = QrPairingPayload::from_qr_uri(&qr.to_qr_uri().expect("uri")).expect("parse");
    let shared_a = alice.diffie_hellman(bob.public_bytes()).expect("dh a");
    let shared_b = bob
        .diffie_hellman(&parsed.sender_public_bytes().expect("pub"))
        .expect("dh b");
    let keys_a = LanSessionKeys::derive(
        shared_a,
        &qr.session_id,
        &nonce,
        alice.public_bytes(),
        bob.public_bytes(),
    )
    .expect("keys a");
    let keys_b = LanSessionKeys::derive(
        shared_b,
        &qr.session_id,
        &nonce,
        alice.public_bytes(),
        bob.public_bytes(),
    )
    .expect("keys b");
    let sealed = keys_a
        .seal_chunk(&qr.session_id, 2, 4, b"encrypted lan history payload")
        .expect("seal");
    let opened = keys_b
        .open_chunk(&qr.session_id, 2, 4, &sealed)
        .expect("open");

    // Assert
    assert_eq!(parsed, qr);
    assert_eq!(keys_a.sas_code(), keys_b.sas_code());
    assert_eq!(keys_a.sas_code().len(), 7);
    assert_eq!(opened, b"encrypted lan history payload");
    assert!(matches!(
        keys_b.open_chunk(&qr.session_id, 3, 4, &sealed),
        Err(BackupTransferError::AuthenticationFailed(_))
    ));
    assert!(matches!(
        alice.diffie_hellman(&[0_u8; 32]),
        Err(BackupTransferError::AuthenticationFailed(_))
    ));
}

fn assert_tampered_backup_rejected(
    dst_factory: &DbConnectionFactory,
    backup_file: &std::path::Path,
    pass: &SecretString,
) {
    let mut tampered = fs::read(backup_file).expect("read backup");
    tampered[75] ^= 0x80;
    let bad_file = backup_file.with_extension("tampered");
    fs::write(&bad_file, &tampered).expect("write tampered");
    let res = import_encrypted_backup(dst_factory, &bad_file, pass, &[]);
    assert!(matches!(
        res,
        Err(BackupTransferError::IntegrityCheckFailed(_))
    ));
}

#[tokio::test]
async fn encrypted_local_backup_roundtrip_deduplicates_applies_tombstones_and_rejects_tamper() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let src_factory = DbConnectionFactory::new(DbConfig::new(
        dir.path().join("src.db"),
        DeviceMemoryProfile::Desktop,
    ));
    let dst_factory = DbConnectionFactory::new(DbConfig::new(
        dir.path().join("dst.db"),
        DeviceMemoryProfile::Desktop,
    ));
    let backup_file = dir.path().join("chat_history.chbk");
    seed_backup_pair(&src_factory, &dst_factory).await;
    let (pass, wrong_pass) = (
        SecretString::new("Strong-Recovery-Passphrase-2026!"),
        SecretString::new("Wrong-Passphrase!"),
    );
    let tombstones = vec![ExportedTombstone {
        conversation_id: "c-bk".to_owned(),
        server_msg_id: Some("srv-bk-10".to_owned()),
        timeline_epoch: 1,
        seq_id: 10,
        revoked_at_ms: 99_999,
    }];

    // Act
    let summary = export_encrypted_backup(
        &src_factory,
        &backup_file,
        &pass,
        BackupKdfParams::lightweight_for_tests(),
        50_000,
    )
    .expect("export");
    let wrong_res = import_encrypted_backup(&dst_factory, &backup_file, &wrong_pass, &[]);
    let report =
        import_encrypted_backup(&dst_factory, &backup_file, &pass, &tombstones).expect("import");
    let dst = dst_factory.open_storage().expect("reopen dst");
    let kept = dst
        .reader()
        .search_messages_fts("dong bo du lieu", Some("c-bk".to_owned()), 10, 0)
        .await
        .expect("fts kept");
    let revoked = dst
        .reader()
        .search_messages_fts("dong ho thu hoi", Some("c-bk".to_owned()), 10, 0)
        .await
        .expect("fts revoked");
    dst.writer().shutdown().await.expect("shutdown dst");

    // Assert
    assert!(summary.total_chunks >= 2);
    assert!(matches!(
        wrong_res,
        Err(BackupTransferError::AuthenticationFailed(_))
    ));
    assert_eq!(
        (
            report.messages_inserted,
            report.messages_deduplicated,
            report.tombstones_applied
        ),
        (349, 1, 1)
    );
    assert!(report.fts_reindexed && !kept.is_empty() && revoked.is_empty());
    assert_tampered_backup_rejected(&dst_factory, &backup_file, &pass);
}

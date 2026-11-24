//! Unit tests for iOS NSE append-only encrypted spool ingestion (`US-033` AC#2).

use std::fs;

use tempfile::TempDir;

use super::{NseSpoolEntry, ingest_ios_nse_spool, seal_ios_nse_spool_file};
use crate::e2ee::crypto::SecretKey32;

fn sample_entry(seq: i64, created_ms: i64, body: &str) -> NseSpoolEntry {
    NseSpoolEntry {
        server_msg_id: format!("srv-{seq}"),
        client_msg_id: format!("cli-{seq}"),
        conversation_id: "conv-ios-1".to_owned(),
        timeline_epoch: 1,
        seq_id: seq,
        sender_id: "user-bob".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: body.to_owned(),
        created_at_ms: created_ms,
        received_at_ms: created_ms + 50,
    }
}

#[test]
fn nse_spool_ingests_chronologically_deduplicates_and_cleans_up_files() {
    // Arrange
    let dir = TempDir::new().unwrap();
    let spool_key = SecretKey32::random().unwrap();
    let e2 = sample_entry(2, 2_000, "Tin thu hai");
    let e1 = sample_entry(1, 1_000, "Tin thu nhat");
    let e1_dup = sample_entry(1, 1_000, "Tin thu nhat");

    seal_ios_nse_spool_file(dir.path(), &spool_key, &e2).unwrap();
    seal_ios_nse_spool_file(dir.path(), &spool_key, &e1).unwrap();
    seal_ios_nse_spool_file(dir.path(), &spool_key, &e1_dup).unwrap();
    // Non-spool file in App Group must be ignored & untouched.
    fs::write(dir.path().join("readme.txt"), b"keep-me").unwrap();

    // Act
    let batch = ingest_ios_nse_spool(dir.path(), &spool_key).unwrap();
    let bodies: Vec<String> = batch.entries.iter().map(|e| e.body_text.clone()).collect();
    let report = batch.delete_processed_files().unwrap();

    // Assert
    assert_eq!(bodies, vec!["Tin thu nhat", "Tin thu hai"]);
    assert_eq!(report.files_scanned, 3);
    assert_eq!(report.messages_ingested, 2);
    assert_eq!(report.duplicates_skipped, 1);
    assert_eq!(report.corrupted_skipped, 0);
    assert_eq!(report.files_deleted, 3);
    assert!(dir.path().join("readme.txt").exists());
    assert!(format!("{e1:?}").contains("[REDACTED]"));
}

#[test]
fn nse_spool_rejects_tampered_and_wrong_key_files_without_deleting_them() {
    // Arrange
    let dir = TempDir::new().unwrap();
    let right_key = SecretKey32::random().unwrap();
    let wrong_key = SecretKey32::random().unwrap();
    let good_path =
        seal_ios_nse_spool_file(dir.path(), &right_key, &sample_entry(10, 5_000, "Mat khau"))
            .unwrap();
    let tampered_path = dir.path().join("9999999999999999_bad.spool.enc");
    fs::write(&tampered_path, b"NSEP\x01corrupted-bytes-and-fake-tag-0000").unwrap();

    // Act — wrong key leaves everything untouched
    let wrong_batch = ingest_ios_nse_spool(dir.path(), &wrong_key).unwrap();
    let wrong_report = wrong_batch.delete_processed_files().unwrap();
    let good_existed_after_wrong_key = good_path.exists();

    // Act — right key ingests valid file and skips tampered file safely
    let right_batch = ingest_ios_nse_spool(dir.path(), &right_key).unwrap();
    let right_report = right_batch.delete_processed_files().unwrap();

    // Assert
    assert_eq!(wrong_report.messages_ingested, 0);
    assert_eq!(wrong_report.corrupted_skipped, 2);
    assert_eq!(wrong_report.files_deleted, 0);
    assert!(good_existed_after_wrong_key);

    assert_eq!(right_report.files_scanned, 2);
    assert_eq!(right_report.messages_ingested, 1);
    assert_eq!(right_report.corrupted_skipped, 1);
    assert_eq!(right_report.files_deleted, 1);
    assert!(!good_path.exists());
    assert!(tampered_path.exists());
}

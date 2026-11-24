use tempfile::tempdir;

use crate::security::Redacted;

use super::{BackupKdfParams, open_bytes, open_file, seal_bytes, seal_file};

#[test]
fn backup_aead_roundtrips_empty_small_and_multi_chunk_payloads() {
    // Arrange
    let pass = Redacted::new("correct-horse-battery-staple-2026".to_owned());
    let mut kdf = BackupKdfParams::fast_for_tests();
    kdf.chunk_size = 4_096;
    let payloads: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"single-chunk backup dump".to_vec(),
        (0..15_000_usize)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect(),
    ];

    // Act & Assert
    for plain in payloads {
        let sealed = seal_bytes(&plain, &pass, kdf).unwrap();
        assert_ne!(sealed, plain);
        let opened = open_bytes(&sealed, &pass).unwrap();
        assert_eq!(opened, plain);
    }
}

#[test]
fn backup_aead_detects_single_byte_tamper_anywhere_in_sealed_stream() {
    // Arrange
    let pass = Redacted::new("tamper-detection-passphrase".to_owned());
    let mut kdf = BackupKdfParams::fast_for_tests();
    kdf.chunk_size = 4_096;
    let plain: Vec<u8> = (0..10_000_usize)
        .map(|i| u8::try_from((i * 17) % 256).unwrap())
        .collect();
    let sealed = seal_bytes(&plain, &pass, kdf).unwrap();

    // Act & Assert: flip 1 bit at header, middle, and final tag positions
    let probe_positions = [
        0,
        5,
        12,
        24,
        40,
        46,
        50,
        sealed.len() / 2,
        sealed.len() - 17,
        sealed.len() - 1,
    ];
    for pos in probe_positions {
        let mut tampered = sealed.clone();
        tampered[pos] ^= 0x01;
        assert!(
            open_bytes(&tampered, &pass).is_err(),
            "tamper at byte offset {pos} must be rejected"
        );
    }
}

#[test]
fn backup_aead_detects_truncation_trailing_garbage_and_wrong_passphrase() {
    // Arrange
    let pass = Redacted::new("primary-passphrase".to_owned());
    let wrong_pass = Redacted::new("wrong-passphrase".to_owned());
    let mut kdf = BackupKdfParams::fast_for_tests();
    kdf.chunk_size = 4_096;
    let plain = vec![0xAB_u8; 9_000];
    let sealed = seal_bytes(&plain, &pass, kdf).unwrap();

    // Act & Assert
    assert!(open_bytes(&sealed, &wrong_pass).is_err());

    // Truncate final chunk cleanly at chunk boundary -> is_final AAD flag catches it!
    let first_chunk_len = u32::from_be_bytes([sealed[46], sealed[47], sealed[48], sealed[49]]);
    let truncated_at_boundary = &sealed[..(46 + 4 + usize::try_from(first_chunk_len).unwrap())];
    assert!(open_bytes(truncated_at_boundary, &pass).is_err());

    // Append trailing garbage
    let mut with_extra = sealed.clone();
    with_extra.extend_from_slice(&[0x00, 0x00, 0x00, 0x10]);
    assert!(open_bytes(&with_extra, &pass).is_err());
}

#[test]
fn backup_aead_file_roundtrip_leaves_no_output_file_when_tampered() {
    // Arrange
    let dir = tempdir().unwrap();
    let src = dir.path().join("pg_dump.sql");
    let sealed_path = dir.path().join("pg_dump.sql.cbkp");
    let restored_ok = dir.path().join("restored_ok.sql");
    let restored_bad = dir.path().join("restored_bad.sql");
    let pass = Redacted::new("file-passphrase-123".to_owned());
    let content = b"-- SQL backup\nINSERT INTO users VALUES ('alice');\n".repeat(200);
    std::fs::write(&src, &content).unwrap();

    // Act
    let seal_summary =
        seal_file(&src, &sealed_path, &pass, BackupKdfParams::fast_for_tests()).unwrap();
    let open_summary = open_file(&sealed_path, &restored_ok, &pass).unwrap();

    // Tamper 1 byte in sealed file
    let mut bytes = std::fs::read(&sealed_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x80;
    std::fs::write(&sealed_path, &bytes).unwrap();
    let tampered_res = open_file(&sealed_path, &restored_bad, &pass);

    // Assert
    assert_eq!(seal_summary.plaintext_bytes, content.len() as u64);
    assert_eq!(open_summary.plaintext_bytes, content.len() as u64);
    assert_eq!(std::fs::read(&restored_ok).unwrap(), content);
    assert!(tampered_res.is_err());
    assert!(!restored_bad.exists());
}

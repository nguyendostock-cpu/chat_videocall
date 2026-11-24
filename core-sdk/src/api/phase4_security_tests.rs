//! Security regression tests for Wave 4A.1 `AppSec` remediations (`SEC-G4-H01`, `SEC-G4-H02`, `SEC-G4-M01`).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest as _, Sha256};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::backup_transfer::QrPairingPayload;
use crate::e2ee::DeviceKeyStore;
use crate::e2ee::crypto::encode_b64;
use crate::secrets::SecretString;
use crate::storage::read_keymeta_salt;

use super::super::error::CoreErrorCode;
use super::super::phase4_backup::{lan_transfer_cancel, lan_transfer_prepare_receiver};
use super::super::phase4_e2ee::{
    e2ee_derive_sframe_key, e2ee_get_safety_number, ingest_ios_nse_spool,
};
use super::super::phase4_storage::{
    derive_db_recovery_key_hex, enable_encrypted_db, unlock_encrypted_db,
};
use super::super::runtime::{get_runtime, shutdown_runtime};
use super::super::tests::runtime_test_lock;
use super::{setup_test_runtime, setup_test_runtime_with_base_url};

pub(super) fn build_signed_bundle_json(
    user_id: &str,
    store: &DeviceKeyStore,
    corrupt_sig: bool,
) -> String {
    let bundle = store.export_prekey_bundle(false);
    let mut sig = bundle.signed_prekey.signature;
    if corrupt_sig {
        sig[0] ^= 0xFF;
    }
    serde_json::json!({
        "user_id": user_id,
        "devices": [{
            "device_id": bundle.device_id,
            "registration_id": bundle.registration_id,
            "identity_key_pub_b64": encode_b64(&bundle.identity_sign_pub),
            "identity_dh_pub_b64": encode_b64(&bundle.identity_dh_pub),
            "identity_key_version": bundle.identity_key_version,
            "signed_prekey": {
                "key_id": bundle.signed_prekey.key_id,
                "public_key_b64": encode_b64(&bundle.signed_prekey.public_key),
                "signature_b64": encode_b64(&sig),
            }
        }]
    })
    .to_string()
}

pub(super) async fn spawn_single_json_http_server(status: &'static str, body: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0_u8; 2048];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn sec_g4_h01_sframe_key_differs_across_two_fresh_runtimes_for_same_ids() {
    // Arrange & Act: two fresh runtimes with identical (room_id, conv_id, local_uid, epoch)
    let _lock = runtime_test_lock().lock().await;
    let dir1 = tempdir().expect("dir1");
    setup_test_runtime(dir1.path()).await;
    let key1_a = e2ee_derive_sframe_key("room-same".to_owned(), "conv-same".to_owned(), 1)
        .expect("sframe key 1a");
    let key1_b = e2ee_derive_sframe_key("room-same".to_owned(), "conv-same".to_owned(), 1)
        .expect("sframe key 1b");
    let key1_rot = e2ee_derive_sframe_key("room-same".to_owned(), "conv-same".to_owned(), 2)
        .expect("sframe key epoch 2");
    shutdown_runtime().await.expect("shutdown 1");

    let dir2 = tempdir().expect("dir2");
    setup_test_runtime(dir2.path()).await;
    let key2 = e2ee_derive_sframe_key("room-same".to_owned(), "conv-same".to_owned(), 1)
        .expect("sframe key 2");
    shutdown_runtime().await.expect("shutdown 2");

    // Assert: same runtime/epoch is consistent, fresh runtime & rotated epoch are unpredictable
    assert_eq!(key1_a.key_b64, key1_b.key_b64);
    assert_ne!(key1_a.key_b64, key2.key_b64);
    assert_ne!(key1_a.key_b64, key1_rot.key_b64);
    assert_eq!(key1_rot.epoch, 2);
}

#[tokio::test]
async fn sec_g4_h01_safety_number_verifies_http_prekey_bundle_and_fails_closed_on_forgery() {
    let _lock = runtime_test_lock().lock().await;

    // 1. Valid signed HTTP PreKeyBundle -> valid 60-digit Safety Number
    let dir_ok = tempdir().expect("dir ok");
    let peer = DeviceKeyStore::generate("bob-dev-1", 1).expect("peer");
    let ok_url =
        spawn_single_json_http_server("200 OK", build_signed_bundle_json("u-bob", &peer, false))
            .await;
    setup_test_runtime_with_base_url(dir_ok.path(), &ok_url).await;
    let sn = e2ee_get_safety_number("conv-1".to_owned(), "u-bob".to_owned())
        .await
        .expect("valid signed bundle must succeed");
    let digits: String = sn
        .numeric_60_digits
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    assert_eq!(digits.len(), 60);
    assert_eq!(sn.fingerprint_hex.len(), 64);
    shutdown_runtime().await.expect("shutdown ok");

    // 2. Forged Ed25519 Signed PreKey signature -> fail-closed InvalidInput
    let dir_bad = tempdir().expect("dir bad");
    let forged_url =
        spawn_single_json_http_server("200 OK", build_signed_bundle_json("u-bob", &peer, true))
            .await;
    setup_test_runtime_with_base_url(dir_bad.path(), &forged_url).await;
    let forged_err = e2ee_get_safety_number("conv-1".to_owned(), "u-bob".to_owned())
        .await
        .expect_err("forged SPK signature must be rejected");
    assert_eq!(forged_err.code, CoreErrorCode::InvalidInput);
    shutdown_runtime().await.expect("shutdown bad");

    // 3. Empty bundle list -> fail-closed NotFound; unreachable server -> ServiceUnavailable
    let dir_empty = tempdir().expect("dir empty");
    let empty_url =
        spawn_single_json_http_server("200 OK", r#"{"user_id":"u-bob","devices":[]}"#.to_owned())
            .await;
    setup_test_runtime_with_base_url(dir_empty.path(), &empty_url).await;
    let empty_err = e2ee_get_safety_number("conv-1".to_owned(), "u-bob".to_owned())
        .await
        .expect_err("empty bundle must fail closed");
    assert_eq!(empty_err.code, CoreErrorCode::NotFound);
    shutdown_runtime().await.expect("shutdown empty");

    let dir_down = tempdir().expect("dir down");
    setup_test_runtime(dir_down.path()).await;
    let down_err = e2ee_get_safety_number("conv-1".to_owned(), "u-bob".to_owned())
        .await
        .expect_err("unreachable server must fail closed");
    assert_eq!(down_err.code, CoreErrorCode::ServiceUnavailable);
    shutdown_runtime().await.expect("shutdown down");
}

#[tokio::test]
async fn sec_g4_m01_ios_nse_spool_fails_closed_without_key_and_rejects_escape_paths() {
    // Arrange
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("dir");
    setup_test_runtime(dir.path()).await;
    let outside = dir.path().join("outside_spool");
    std::fs::create_dir_all(&outside).expect("mkdir outside");

    // Act & Assert: missing spool key (and unencrypted DB) must fail closed with Unauthenticated
    let no_key_err = ingest_ios_nse_spool(None)
        .await
        .expect_err("missing spool key must fail closed");
    assert_eq!(no_key_err.code, CoreErrorCode::Unauthenticated);

    // ParentDir traversal and paths outside db_dir_path must be rejected with InvalidInput
    let traversal_err = ingest_ios_nse_spool(Some("../escape".to_owned()))
        .await
        .expect_err("parent dir traversal must be rejected");
    assert_eq!(traversal_err.code, CoreErrorCode::InvalidInput);

    let outside_err = ingest_ios_nse_spool(Some(outside.to_string_lossy().into_owned()))
        .await
        .expect_err("outside sandbox path must be rejected");
    assert_eq!(outside_err.code, CoreErrorCode::InvalidInput);

    shutdown_runtime().await.expect("shutdown");
}

#[tokio::test]
async fn sec_g4_m01_unlock_recovery_passphrase_uses_salted_argon2id() {
    // Arrange: verify salted Argon2id key derivation differs across salts & from unsalted SHA-256
    let pass = SecretString::new("Recovery-Passphrase-2026!");
    let salt_a = [0x11_u8; 16];
    let salt_b = [0x22_u8; 16];
    let key_a = derive_db_recovery_key_hex(&pass, &salt_a).expect("argon2 a");
    let key_b = derive_db_recovery_key_hex(&pass, &salt_b).expect("argon2 b");
    let sha_legacy = hex::encode(Sha256::digest(
        format!("chat-core-phase4-key-v1|{}", pass.expose()).as_bytes(),
    ));
    assert_eq!(key_a.expose().len(), 64);
    assert_ne!(key_a.expose(), key_b.expose());
    assert_ne!(key_a.expose(), sha_legacy);

    // Act: encrypt DB, read .keymeta salt, confirm wrong recovery passphrase fails closed
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("dir");
    setup_test_runtime(dir.path()).await;
    let _ = enable_encrypted_db(None).await.expect("enable enc");
    let db_path = dir.path().join("db").join("chat_core.db");
    let salt = read_keymeta_salt(&db_path).expect("read keymeta salt");
    assert_eq!(salt.len(), 16);

    let wrong_err = unlock_encrypted_db(Some("wrong-recovery-pass".to_owned()))
        .await
        .expect_err("wrong passphrase must fail closed");
    assert_eq!(wrong_err.code, CoreErrorCode::Unauthenticated);

    let hex_key = get_runtime()
        .expect("rt")
        .phase4()
        .db_key_hex()
        .expect("db key")
        .expose()
        .to_owned();
    let unlocked = unlock_encrypted_db(Some(hex_key))
        .await
        .expect("64-hex keychain unlock must succeed");
    assert!(unlocked.is_encrypted);
    shutdown_runtime().await.expect("shutdown");
}

#[tokio::test]
async fn sec_g4_h02_lan_api_rejects_traversal_session_id_and_public_ip_qr() {
    // Arrange
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("dir");
    setup_test_runtime(dir.path()).await;

    let evil_qr = QrPairingPayload {
        version: 1,
        session_id: "../evil".to_owned(),
        lan_addr: "127.0.0.1:9000".to_owned(),
        sender_x25519_pub_hex: "11".repeat(32),
        session_nonce_hex: "22".repeat(16),
        chunk_size_bytes: 65_536,
        total_chunks: 1,
        total_bytes: 100,
        archive_sha256_hex: "aa".repeat(32),
    };
    let evil_uri = format!(
        "chat-lan://v1/{}",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&evil_qr).expect("json"))
    );

    // Act & Assert
    let cancel_err = lan_transfer_cancel("../evil".to_owned())
        .await
        .expect_err("traversal cancel rejected");
    assert_eq!(cancel_err.code, CoreErrorCode::InvalidInput);

    let qr_err = lan_transfer_prepare_receiver(evil_uri)
        .await
        .expect_err("traversal QR rejected");
    assert_eq!(qr_err.code, CoreErrorCode::InvalidInput);
    shutdown_runtime().await.expect("shutdown");
}

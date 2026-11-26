//! Unit and integration tests for Phase 4 FRB v2 APIs (`US-031`..`US-033`, `US-043`..`US-045`,
//! and `CLOSE_PRODUCER`).

use chat_proto::v1 as proto;
use tempfile::tempdir;

use crate::e2ee::{DeviceKeyStore, NseSpoolEntry, SecretKey32, seal_ios_nse_spool_file};
use crate::secrets::SecretString;
use crate::storage::{ConversationRow, NewMessageRecord};

use super::dto::{ClientPlatform, CoreInitConfig, NetworkStatus};
use super::error::CoreErrorCode;
use super::phase4_backup::{
    export_encrypted_backup, import_encrypted_backup, lan_transfer_cancel,
    lan_transfer_get_sender_status, lan_transfer_prepare_receiver, lan_transfer_start_receiver,
    lan_transfer_start_sender,
};
use super::phase4_e2ee::{
    e2ee_acknowledge_key_change, e2ee_derive_sframe_key, e2ee_get_conversation_status,
    e2ee_get_safety_number, e2ee_initialize_device_keys, e2ee_mark_identity_verified,
    e2ee_recover_desync_session, e2ee_set_conversation_enabled, ingest_ios_nse_spool,
};
use super::phase4_state::KEY_IOS_NSE_SPOOL_HEX;
use super::phase4_storage::{
    check_storage_pressure, enable_encrypted_db, evict_media_cache_for_low_storage,
    get_local_db_encryption_status, get_storage_health, verify_local_db_integrity,
};
use super::phase4_telemetry::{
    get_telemetry_sample_preview, get_telemetry_status, get_transport_diagnostics,
    set_preferred_media_region, set_telemetry_opt_in,
};
use super::runtime::{get_runtime, init_runtime_with_volatile_secrets, shutdown_runtime};
use super::sfu_wire_parser::{parse_close_producer_id, parse_sfu_control_action};
use super::system::on_network_changed;
use super::tests::runtime_test_lock;

#[path = "phase4_security_tests.rs"]
mod security_tests;
#[path = "phase4_wave4c_tests.rs"]
mod wave4c_tests;

use security_tests::{build_signed_bundle_json, spawn_single_json_http_server};

pub(super) async fn setup_test_runtime_with_base_url(root: &std::path::Path, base_url: &str) {
    let db_dir = root.join("db");
    let media_dir = root.join("media");
    let cfg = CoreInitConfig {
        db_dir_path: db_dir.to_string_lossy().into_owned(),
        media_cache_dir_path: media_dir.to_string_lossy().into_owned(),
        server_base_url: base_url.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        platform: ClientPlatform::Windows,
        app_version: "0.4.0".to_owned(),
        device_name: "wp40-test".to_owned(),
        mobile_db_key_hex: None,
    };
    init_runtime_with_volatile_secrets(cfg)
        .await
        .expect("init runtime");
}

pub(super) async fn setup_test_runtime(root: &std::path::Path) {
    setup_test_runtime_with_base_url(root, "http://127.0.0.1:9").await;
}

async fn seed_message(conv_id: &str, client_id: &str, server_id: &str, body: &str) {
    let rt = get_runtime().expect("runtime");
    rt.storage()
        .writer()
        .upsert_conversation(ConversationRow {
            id: conv_id.to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Phase 4 Room".to_owned()),
            avatar_media_id: None,
            my_role: "MEMBER".to_owned(),
            current_epoch: 1,
            server_head_seq: 1,
            last_read_seq_id: 0,
            unread_count: 1,
            muted_until_ms: None,
            last_message_preview: Some(body.to_owned()),
            last_message_at_ms: Some(1_760_000_000_000),
            updated_at_ms: 1_760_000_000_000,
        })
        .await
        .expect("upsert conv");
    let _ = rt
        .storage()
        .writer()
        .insert_message(NewMessageRecord {
            server_msg_id: Some(server_id.to_owned()),
            client_msg_id: client_id.to_owned(),
            conversation_id: conv_id.to_owned(),
            timeline_epoch: 1,
            seq_id: Some(1),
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
            created_at_ms: 1_760_000_000_000,
        })
        .await
        .expect("insert msg");
}

#[test]
fn close_producer_wire_parser_maps_proto_action_and_extracts_producer_id() {
    // Arrange & Act
    let action_short = parse_sfu_control_action("CLOSE_PRODUCER");
    let action_full = parse_sfu_control_action("SFU_CONTROL_ACTION_CLOSE_PRODUCER");
    let action_lower = parse_sfu_control_action("close_producer");
    let pid = parse_close_producer_id(r#"{"producer_id":"prod-screen-42"}"#);
    let missing = parse_close_producer_id(r#"{"producer_id":"   "}"#);

    // Assert
    assert_eq!(action_short, Some(proto::SfuControlAction::CloseProducer));
    assert_eq!(action_full, Some(proto::SfuControlAction::CloseProducer));
    assert_eq!(action_lower, Some(proto::SfuControlAction::CloseProducer));
    assert_eq!(pid.as_deref(), Some("prod-screen-42"));
    assert_eq!(missing, None);
}

#[tokio::test]
async fn phase4_encrypted_vfs_and_low_disk_preserve_messages() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    setup_test_runtime(dir.path()).await;
    seed_message("conv-p4", "cli-1", "srv-1", "đồng bộ dữ liệu mã hóa").await;

    let before = get_local_db_encryption_status().await.expect("status");
    assert!(!before.is_encrypted);
    assert_eq!(before.vfs_scheme, "PLAINTEXT");

    let migrated = enable_encrypted_db(None)
        .await
        .expect("enable encrypted db");
    assert!(migrated.migrated_from_plaintext);
    assert!(migrated.integrity_ok);
    assert!(verify_local_db_integrity().await.expect("integrity"));

    let after = get_local_db_encryption_status()
        .await
        .expect("status after");
    assert!(after.is_encrypted);
    assert_eq!(after.vfs_scheme, "CHACHA20_HKDF_VFS_V1");
    assert_eq!(after.message_count, 1);

    let low = check_storage_pressure(24 * 1024 * 1024)
        .await
        .expect("low disk");
    assert!(low.low_storage_active);
    assert_eq!(
        low.freed_bytes, 0,
        "default ASK_BEFORE_FREE must never silently evict"
    );
    assert!(low.text_messages_preserved);
    let health = get_storage_health().await.expect("health");
    assert!(health.low_storage_active);
    assert_eq!(
        health.freed_bytes, 0,
        "get_storage_health must be 100% read-only"
    );
    assert!(
        evict_media_cache_for_low_storage()
            .await
            .expect("evict")
            .text_messages_preserved
    );
    shutdown_runtime().await.expect("shutdown");
}

#[tokio::test]
async fn phase4_backup_aead_and_lan_qr_transfer_roundtrip() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    setup_test_runtime(dir.path()).await;
    seed_message("conv-bak", "cli-b1", "srv-b1", "lịch sử backup mã hóa").await;

    let bak_path = dir.path().join("chat_p4.bak");
    let bak_str = bak_path.to_string_lossy().into_owned();
    let exported = export_encrypted_backup(bak_str.clone(), "StrongPass!2026".to_owned())
        .await
        .expect("export");
    assert_eq!(exported.message_count, 1);
    assert!(!exported.sha256_hex.is_empty());

    let bad_err = import_encrypted_backup(bak_str.clone(), "WrongPass!999".to_owned())
        .await
        .expect_err("wrong pass must fail");
    assert_eq!(bad_err.code, CoreErrorCode::Unauthenticated);

    let imported = import_encrypted_backup(bak_str, "StrongPass!2026".to_owned())
        .await
        .expect("import");
    assert!(imported.fts_reindexed);
    assert_eq!(imported.deduplicated_messages, 1);

    let sender = lan_transfer_start_sender(Some(0))
        .await
        .expect("lan sender");
    assert!(sender.qr_payload.starts_with("chat-lan://v1/"));
    assert!(sender.sas_code.is_empty());
    let prepared = lan_transfer_prepare_receiver(sender.qr_payload.clone())
        .await
        .expect("lan prepare");
    assert_eq!(prepared.session_id, sender.session_id);
    assert_eq!(prepared.sas_code.len(), 7);
    let sender_status = lan_transfer_get_sender_status()
        .await
        .expect("sender status");
    assert_eq!(sender_status.sas_code, prepared.sas_code);
    let completed = lan_transfer_start_receiver(sender.qr_payload)
        .await
        .expect("lan recv");
    assert_eq!(completed.state, "COMPLETED");
    assert_eq!(completed.sas_code, prepared.sas_code);
    lan_transfer_cancel(sender.session_id)
        .await
        .expect("lan cancel");

    shutdown_runtime().await.expect("shutdown");
}

#[tokio::test]
async fn phase4_e2ee_safety_number_sframe_and_ios_nse_spool() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    let peer_keys = DeviceKeyStore::generate("alice-ios", 2).expect("peer keys");
    let body = build_signed_bundle_json("u-alice", &peer_keys, false);
    let base_url = spawn_single_json_http_server("200 OK", body).await;
    setup_test_runtime_with_base_url(dir.path(), &base_url).await;
    seed_message("conv-e2ee", "cli-e1", "srv-e1", "hello").await;

    let keys = e2ee_initialize_device_keys(25).expect("init keys");
    assert!(keys.available_one_time_prekeys >= 25);

    let enabled = e2ee_set_conversation_enabled("conv-e2ee".to_owned(), true, true)
        .await
        .expect("enable e2ee");
    assert!(enabled.e2ee_enabled && enabled.sframe_enabled);

    let sn = e2ee_get_safety_number("conv-e2ee".to_owned(), "u-alice".to_owned())
        .await
        .expect("safety number");
    let digits_only: String = sn
        .numeric_60_digits
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    assert_eq!(digits_only.len(), 60);
    assert!(!sn.is_verified);

    let verified = e2ee_mark_identity_verified(
        "conv-e2ee".to_owned(),
        "u-alice".to_owned(),
        Some(sn.fingerprint_hex),
    )
    .await
    .expect("mark verified");
    assert!(verified.is_verified);

    e2ee_acknowledge_key_change("conv-e2ee".to_owned(), "u-alice".to_owned(), None)
        .await
        .expect("ack key change");
    assert!(
        e2ee_recover_desync_session("conv-e2ee".to_owned(), "msg-desync-1".to_owned())
            .expect("recover desync")
    );
    assert!(
        e2ee_get_conversation_status("conv-e2ee".to_owned())
            .await
            .expect("conv status")
            .e2ee_enabled
    );
    let sframe =
        e2ee_derive_sframe_key("room-1".to_owned(), "conv-e2ee".to_owned(), 1).expect("sframe key");
    assert_eq!(sframe.epoch, 1);
    assert!(format!("{sframe:?}").contains("[REDACTED]"));
    shutdown_runtime().await.expect("shutdown");
}

#[tokio::test]
async fn phase4_ios_nse_spool_ingests_and_deletes_encrypted_entries() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    setup_test_runtime(dir.path()).await;
    seed_message("conv-e2ee", "cli-e1", "srv-e1", "hello").await;

    let spool_dir = dir.path().join("db").join("ios_nse_spool");
    let rt = get_runtime().expect("rt");
    let spool_key = SecretKey32::random().expect("spool key");
    let spool_hex = SecretString::new(hex::encode(spool_key.as_bytes()));
    rt.store_secret(KEY_IOS_NSE_SPOOL_HEX, &spool_hex)
        .expect("store spool key");
    let _ = seal_ios_nse_spool_file(
        &spool_dir,
        &spool_key,
        &NseSpoolEntry {
            server_msg_id: "srv-nse-1".to_owned(),
            client_msg_id: "cli-nse-1".to_owned(),
            conversation_id: "conv-e2ee".to_owned(),
            timeline_epoch: 1,
            seq_id: 2,
            sender_id: "u-alice".to_owned(),
            msg_type: "TEXT".to_owned(),
            body_text: "decrypted in ios nse".to_owned(),
            created_at_ms: 1_760_000_001_000,
            received_at_ms: 1_760_000_001_500,
        },
    )
    .expect("seal spool");
    let report = ingest_ios_nse_spool(None).await.expect("ingest spool");
    assert_eq!(report.files_scanned, 1);
    assert_eq!(report.messages_ingested, 1);
    assert_eq!(report.files_deleted, 1);
    shutdown_runtime().await.expect("shutdown");
}

#[tokio::test]
async fn phase4_telemetry_opt_in_zero_pii_and_region_diagnostics() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    setup_test_runtime(dir.path()).await;

    let t_default = get_telemetry_status().await.expect("telemetry default");
    assert!(!t_default.opt_in_enabled);
    set_telemetry_opt_in(true).await.expect("opt-in true");
    assert!(
        get_telemetry_status()
            .await
            .expect("telemetry on")
            .opt_in_enabled
    );

    let sample_json = get_telemetry_sample_preview().expect("sample json");
    assert!(sample_json.contains("SQLITE_HEALTH"));
    assert!(!sample_json.contains("u-alice"));

    let region = set_preferred_media_region(Some("eu-west".to_owned()))
        .await
        .expect("set region");
    assert_eq!(region.active_region, "eu-west");

    on_network_changed(NetworkStatus::Online)
        .await
        .expect("network changed");
    let diag = get_transport_diagnostics().await.expect("diagnostics");
    assert_eq!(diag.active_media_region, "eu-west");
    assert_eq!(diag.smart_heartbeat_secs, 30);
    assert!(diag.is_relearning_heartbeat);
    shutdown_runtime().await.expect("shutdown");
}

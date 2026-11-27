//! Integration tests for Sub-Wave 5.1B Client Storage `S-Phase 1`:
//! - `inspect_storage_breakdown` & `execute_storage_cleanup` (consent gate, 4 flags, staging > 1h)
//! - `get_storage_policy` / `set_storage_policy` / `report_host_available_disk_bytes`
//! - `phase4_headroom` (`QuotaExceeded` + `error.storage.insufficient_headroom` across 4 heavy ops)
//! - Async yielding `run_idle_maintenance` (real `reclaimed_bytes` + immediate stop on active call)
//! - `wipe_and_reopen_local_storage` (`delete_account`, `auth_logout`, account switch A->B keeping
//!   User B's session tokens, and same-user A->logout->A preserving 100% offline history).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use tempfile::tempdir;
use tokio::net::TcpListener;

use crate::backup_transfer::QrPairingPayload;
use crate::call_fsm::{CallCommand, CallMediaKind};
use crate::secrets::KEY_REFRESH_TOKEN;
use crate::storage::{ConversationRow, MediaCacheRow, NewMessageRecord};

use super::auth::{auth_login, auth_logout, delete_account};
use super::dto::{ClientPlatform, CoreEvent, CoreInitConfig};
use super::dto_auth::LoginInput;
use super::dto_storage::{StorageAlertLevelDto, StorageCleanupPlanDto, StoragePolicyDto};
use super::error::CoreErrorCode;
use super::media::{cancel_media_transfer, send_media_file_with_options};
use super::phase4_backup::{
    export_encrypted_backup, import_encrypted_backup, lan_transfer_start_receiver,
};
use super::phase4_headroom::HINT_INSUFFICIENT_HEADROOM;
use super::phase4_storage::{check_storage_pressure, enable_encrypted_db, get_storage_health};
use super::runtime::{
    META_CURRENT_USER_ID, META_DB_OWNER_USER_ID, META_DEVICE_ID, get_runtime, init_runtime,
    init_runtime_with_volatile_secrets, shutdown_runtime, subscribe_event_bus,
};
use super::storage_management::{
    execute_storage_cleanup, get_storage_policy, inspect_storage_breakdown,
    report_host_available_disk_bytes, set_storage_policy,
};
use super::system::run_idle_maintenance;
use super::tests::mock_wire::{read_http_req, write_http_json};
use super::tests::runtime_test_lock;

struct SeededBreakdownFiles {
    img_rec: PathBuf,
    img_thumb: PathBuf,
    doc_old: PathBuf,
    part_file: PathBuf,
    fresh_staging: PathBuf,
    staging_dir: PathBuf,
}

async fn init_storage_test_runtime(root: &Path, base_url: &str) {
    let cfg = CoreInitConfig {
        db_dir_path: root.join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: root.join("media_cache").to_string_lossy().into_owned(),
        server_base_url: base_url.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        platform: ClientPlatform::Windows,
        app_version: "0.5.1".to_owned(),
        device_name: "wave51b-test".to_owned(),
        mobile_db_key_hex: None,
    };
    init_runtime_with_volatile_secrets(cfg)
        .await
        .expect("init runtime");
}

async fn seed_conv_and_text(conv_id: &str, title: &str, body: &str) {
    let rt = get_runtime().expect("rt");
    rt.storage()
        .writer()
        .upsert_conversation(ConversationRow {
            id: conv_id.to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some(title.to_owned()),
            avatar_media_id: None,
            my_role: "OWNER".to_owned(),
            current_epoch: 1,
            server_head_seq: 1,
            last_read_seq_id: 1,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: Some(body.to_owned()),
            last_message_at_ms: Some(10_000),
            updated_at_ms: 10_000,
        })
        .await
        .expect("conv");
    rt.storage()
        .writer()
        .insert_message(NewMessageRecord {
            server_msg_id: Some(format!("srv-{conv_id}")),
            client_msg_id: format!("cli-{conv_id}"),
            conversation_id: conv_id.to_owned(),
            timeline_epoch: 1,
            seq_id: Some(1),
            seq_sub_order: 0,
            sender_id: "u-a".to_owned(),
            msg_type: "TEXT".to_owned(),
            body_text: Some(body.to_owned()),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: 10_000,
        })
        .await
        .expect("msg");
}

async fn seed_breakdown_media_files(root: &Path) -> SeededBreakdownFiles {
    let cache_dir = root.join("media_cache");
    let staging_dir = root.join("media_staging");
    fs::create_dir_all(&cache_dir).expect("mkdir cache");
    fs::create_dir_all(&staging_dir).expect("mkdir staging");

    let files = SeededBreakdownFiles {
        img_rec: cache_dir.join("m1_file_a.jpg"),
        img_thumb: cache_dir.join("m1_thumb_a.jpg"),
        doc_old: cache_dir.join("m2_file_old.pdf"),
        part_file: cache_dir.join("orphan.part"),
        fresh_staging: staging_dir.join("fresh_pick.jpg"),
        staging_dir,
    };
    fs::write(&files.img_rec, vec![1_u8; 200_000]).expect("write img");
    fs::write(&files.img_thumb, vec![2_u8; 20_000]).expect("write thumb");
    fs::write(&files.doc_old, vec![3_u8; 150_000]).expect("write old doc");
    fs::write(&files.part_file, vec![4_u8; 30_000]).expect("write part");
    fs::write(&files.fresh_staging, vec![5_u8; 40_000]).expect("write fresh staging");

    let now_ms = Utc::now().timestamp_millis();
    let rt = get_runtime().expect("rt");
    let rows = [
        MediaCacheRow {
            media_id: "m-rec".to_owned(),
            conversation_id: Some("c-room1".to_owned()),
            file_name: "a.jpg".to_owned(),
            mime_type: "image/jpeg".to_owned(),
            size_bytes: 200_000,
            local_path: Some(files.img_rec.to_string_lossy().into_owned()),
            thumbnail_path: Some(files.img_thumb.to_string_lossy().into_owned()),
            download_status: "READY".to_owned(),
            last_accessed_at_ms: now_ms,
            media_kind: "IMAGE".to_owned(),
            expires_at_ms: Some(now_ms + 10 * 86_400_000),
            ..MediaCacheRow::default()
        },
        MediaCacheRow {
            media_id: "m-old".to_owned(),
            conversation_id: Some("c-room1".to_owned()),
            file_name: "old.pdf".to_owned(),
            mime_type: "application/pdf".to_owned(),
            size_bytes: 150_000,
            local_path: Some(files.doc_old.to_string_lossy().into_owned()),
            download_status: "READY".to_owned(),
            last_accessed_at_ms: now_ms - 15 * 86_400_000,
            media_kind: "FILE".to_owned(),
            expires_at_ms: Some(now_ms - 86_400_000),
            ..MediaCacheRow::default()
        },
    ];
    for row in rows {
        rt.storage()
            .writer()
            .upsert_media_cache(row)
            .await
            .expect("media row");
    }
    files
}

async fn assert_consent_cleanup_flow(files: &SeededBreakdownFiles) {
    let ack_err = execute_storage_cleanup(StorageCleanupPlanDto {
        clean_orphans_and_temp: false,
        clean_recoverable_media_under_14d: false,
        clean_local_only_media_over_14d: true,
        explicit_permanent_loss_ack: false,
        optimize_sqlite_in_place: false,
        conversation_id_filter: None,
        staging_dir_path: None,
    })
    .await
    .expect_err("must require ack");
    assert_eq!(ack_err.code, CoreErrorCode::InvalidInput);
    assert_eq!(
        ack_err.user_hint_key,
        "error.storage.permanent_loss_ack_required"
    );

    let res1 = execute_storage_cleanup(StorageCleanupPlanDto {
        clean_orphans_and_temp: true,
        clean_recoverable_media_under_14d: true,
        clean_local_only_media_over_14d: false,
        explicit_permanent_loss_ack: false,
        optimize_sqlite_in_place: true,
        conversation_id_filter: Some("c-room1".to_owned()),
        staging_dir_path: Some(files.staging_dir.to_string_lossy().into_owned()),
    })
    .await
    .expect("cleanup 1");
    assert_eq!(
        (
            res1.freed_orphans_bytes,
            res1.freed_recoverable_media_bytes,
            res1.freed_local_only_media_bytes,
        ),
        (30_000, 220_000, 0)
    );
    assert!(
        res1.text_messages_preserved
            && !files.img_rec.exists()
            && !files.img_thumb.exists()
            && !files.part_file.exists()
    );
    assert!(files.doc_old.exists() && files.fresh_staging.exists());

    let res2 = execute_storage_cleanup(StorageCleanupPlanDto {
        clean_orphans_and_temp: false,
        clean_recoverable_media_under_14d: false,
        clean_local_only_media_over_14d: true,
        explicit_permanent_loss_ack: true,
        optimize_sqlite_in_place: false,
        conversation_id_filter: None,
        staging_dir_path: None,
    })
    .await
    .expect("cleanup 2");
    assert_eq!(res2.freed_local_only_media_bytes, 150_000);
    assert!(!files.doc_old.exists());
}

#[tokio::test]
async fn breakdown_policy_and_consent_cleanup_enforce_ack_and_preserve_messages() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    init_storage_test_runtime(dir.path(), "http://127.0.0.1:9").await;
    seed_conv_and_text("c-room1", "Phòng 1", "tin nhắn phải còn nguyên vẹn").await;
    let files = seed_breakdown_media_files(dir.path()).await;

    let policy = get_storage_policy().await.expect("policy");
    assert_eq!(
        (policy.cleanup_mode.as_str(), policy.media_cache_quota_bytes),
        ("ASK_BEFORE_FREE", 524_288_000)
    );

    let bd = inspect_storage_breakdown(
        Some(30 * 1024 * 1024),
        Some(files.staging_dir.to_string_lossy().into_owned()),
    )
    .await
    .expect("breakdown");
    assert_eq!(
        (bd.probe_source.as_str(), bd.alert_level),
        ("HOST_NATIVE", StorageAlertLevelDto::Critical)
    );
    assert_eq!(
        (
            bd.images_bytes,
            bd.thumbnails_bytes,
            bd.documents_bytes,
            bd.orphans_and_temp_bytes,
        ),
        (200_000, 20_000, 150_000, 30_000)
    );
    assert_eq!(
        (bd.recoverable_under_14d_bytes, bd.local_only_over_14d_bytes),
        (220_000, 150_000)
    );
    assert_eq!(bd.per_conversation[0].title, "Phòng 1");

    assert_eq!(
        report_host_available_disk_bytes(20 * 1024 * 1024)
            .await
            .expect("host")
            .freed_bytes,
        0
    );
    assert_eq!(get_storage_health().await.expect("health").freed_bytes, 0);
    assert!(files.img_rec.exists() && files.doc_old.exists() && files.part_file.exists());

    assert_consent_cleanup_flow(&files).await;

    let updated = set_storage_policy(StoragePolicyDto {
        cleanup_mode: "AUTO_CLEAN_RECOVERABLE_UNDER_14D".to_owned(),
        media_cache_quota_bytes: 262_144_000,
    })
    .await
    .expect("set policy");
    assert_eq!(get_storage_policy().await.expect("get policy"), updated);

    let rt = get_runtime().expect("rt");
    let fts_hits = rt
        .storage()
        .reader()
        .search_messages_fts("nguyen ven", Some("c-room1".to_owned()), 10, 0)
        .await
        .expect("fts");
    assert_eq!(fts_hits.len(), 1);
    shutdown_runtime().await.expect("shutdown");
}

#[tokio::test]
async fn headroom_guard_blocks_all_four_heavy_operations_with_quota_exceeded() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    init_storage_test_runtime(dir.path(), "http://127.0.0.1:9").await;

    let _ = check_storage_pressure(10 * 1024 * 1024)
        .await
        .expect("seed low disk");

    let enc_err = enable_encrypted_db(None)
        .await
        .expect_err("enable_encrypted_db must fail headroom");
    assert_eq!(
        (enc_err.code, enc_err.user_hint_key.as_str()),
        (CoreErrorCode::QuotaExceeded, HINT_INSUFFICIENT_HEADROOM)
    );

    let bak_path = dir.path().join("out.bak");
    let exp_err = export_encrypted_backup(
        bak_path.to_string_lossy().into_owned(),
        "Pass!2026".to_owned(),
    )
    .await
    .expect_err("export must fail headroom");
    assert_eq!(
        (exp_err.code, exp_err.user_hint_key.as_str()),
        (CoreErrorCode::QuotaExceeded, HINT_INSUFFICIENT_HEADROOM)
    );

    fs::write(&bak_path, vec![0_u8; 64 * 1024]).expect("write dummy bak");
    let imp_err = import_encrypted_backup(
        bak_path.to_string_lossy().into_owned(),
        "Pass!2026".to_owned(),
    )
    .await
    .expect_err("import must fail headroom");
    assert_eq!(
        (imp_err.code, imp_err.user_hint_key.as_str()),
        (CoreErrorCode::QuotaExceeded, HINT_INSUFFICIENT_HEADROOM)
    );

    let qr = QrPairingPayload {
        version: 1,
        session_id: "sess-headroom-1".to_owned(),
        lan_addr: "127.0.0.1:9999".to_owned(),
        sender_x25519_pub_hex: "11".repeat(32),
        session_nonce_hex: "22".repeat(16),
        archive_sha256_hex: "a".repeat(64),
        total_chunks: 4,
        chunk_size_bytes: 65_536,
        total_bytes: 262_144,
    };
    let lan_err = lan_transfer_start_receiver(qr.to_qr_uri().expect("qr uri"))
        .await
        .expect_err("lan recv must fail headroom");
    assert_eq!(
        (lan_err.code, lan_err.user_hint_key.as_str()),
        (CoreErrorCode::QuotaExceeded, HINT_INSUFFICIENT_HEADROOM)
    );

    shutdown_runtime().await.expect("shutdown");
}

#[tokio::test]
async fn async_idle_maintenance_measures_real_reclaimed_bytes_and_yields_on_active_call() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    init_storage_test_runtime(dir.path(), "http://127.0.0.1:9").await;
    seed_conv_and_text("c-vac", "Vac Room", "seed").await;

    let rt = get_runtime().expect("rt");
    let bulk: Vec<NewMessageRecord> = (2..=400_i64)
        .map(|seq| NewMessageRecord {
            server_msg_id: Some(format!("srv-vac-{seq}")),
            client_msg_id: format!("cli-vac-{seq}"),
            conversation_id: "c-vac".to_owned(),
            timeline_epoch: 1,
            seq_id: Some(seq),
            seq_sub_order: 0,
            sender_id: "u-a".to_owned(),
            msg_type: "TEXT".to_owned(),
            body_text: Some("X".repeat(1_024)),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: 10_000 + seq,
        })
        .collect();
    rt.storage()
        .writer()
        .upsert_messages_batch(bulk)
        .await
        .expect("bulk insert");
    rt.storage()
        .writer()
        .delete_conversation("c-vac")
        .await
        .expect("delete conv");

    let _ = rt
        .call_state()
        .handle_command(CallCommand::StartOutgoing {
            call_id: "call-active-1".to_owned(),
            conversation_id: "c-vac".to_owned(),
            local_user_id: "u-a".to_owned(),
            local_device_id: "dev-a".to_owned(),
            remote_user_id: "u-peer".to_owned(),
            media_kind: CallMediaKind::Audio,
            sdp_offer: "v=0\r\n".to_owned(),
            now_ms: 1_000,
        })
        .expect("start outgoing call");
    assert!(rt.call_state().has_active_call());
    let during_call = run_idle_maintenance().await.expect("during call");
    assert_eq!(during_call.reclaimed_bytes, 0);
    assert!(!during_call.wal_checkpointed);

    rt.call_state().reset_all();
    let after_call = run_idle_maintenance().await.expect("after call");
    assert!(after_call.wal_checkpointed);
    assert!(after_call.reclaimed_bytes > 0);
    shutdown_runtime().await.expect("shutdown");
}

async fn serve_auth_lifecycle_mock(listener: TcpListener, seen_second_login: Arc<Mutex<String>>) {
    let mut login_count = 0_usize;
    for _ in 0..24_usize {
        let Ok(Ok((mut sock, _))) =
            tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept()).await
        else {
            break;
        };
        let req = read_http_req(&mut sock).await;
        if req.starts_with("POST /api/v1/auth/login ") {
            login_count += 1;
            if login_count == 2
                && let Ok(mut guard) = seen_second_login.lock()
            {
                *guard = req.clone();
            }
            let body = if req.contains("\"user_b\"") {
                r#"{"user":{"id":"u-b","username":"user_b","display_name":"User B","email":"b@example.com","avatar_media_id":null},"device_id":"dev-b","access_token":"jwt-b","access_expires_in_secs":900,"refresh_token":"ref-b"}"#
            } else {
                r#"{"user":{"id":"u-a","username":"user_a","display_name":"User A","email":"a@example.com","avatar_media_id":null},"device_id":"dev-a","access_token":"jwt-a","access_expires_in_secs":900,"refresh_token":"ref-a"}"#
            };
            write_http_json(&mut sock, "200 OK", body).await;
        } else if req.starts_with("POST /api/v1/auth/logout ")
            || req.starts_with("DELETE /api/v1/users/me ")
        {
            write_http_json(&mut sock, "204 No Content", "").await;
        } else {
            write_http_json(&mut sock, "200 OK", "{}").await;
        }
    }
}

async fn assert_logout_clears_session_but_keeps_owner(expected_owner: &str) {
    let rt = get_runtime().expect("rt");
    assert_eq!(rt.http().current_device_id(), None);
    assert_eq!(
        rt.read_non_empty_meta(META_CURRENT_USER_ID)
            .await
            .expect("m"),
        None
    );
    assert_eq!(
        rt.read_non_empty_meta(META_DEVICE_ID).await.expect("m"),
        None
    );
    assert_eq!(
        rt.read_non_empty_meta(META_DB_OWNER_USER_ID)
            .await
            .expect("m")
            .as_deref(),
        Some(expected_owner)
    );
}

async fn assert_user_b_switched_cleanly(cached_a: &Path) {
    let sess_b = auth_login(LoginInput {
        identifier: "user_b".to_owned(),
        password: "Password!2".to_owned(),
    })
    .await
    .expect("login B");
    assert_eq!(sess_b.user.id, "u-b");
    assert!(!cached_a.exists());
    let rt = get_runtime().expect("rt");
    let conv_a = rt
        .storage()
        .reader()
        .get_conversation("c-user-a")
        .await
        .expect("c");
    assert!(conv_a.is_none());
    assert_eq!(rt.http().current_device_id().as_deref(), Some("dev-b"));
    let access = rt
        .http()
        .current_access_token()
        .map(|s| s.expose().to_owned());
    let refresh = rt
        .read_secret(KEY_REFRESH_TOKEN)
        .expect("sec")
        .map(|s| s.expose().to_owned());
    let owner = rt
        .read_non_empty_meta(META_DB_OWNER_USER_ID)
        .await
        .expect("m");
    assert_eq!(
        (access.as_deref(), refresh.as_deref(), owner.as_deref()),
        (Some("jwt-b"), Some("ref-b"), Some("u-b"))
    );
}

async fn assert_delete_account_wipes_user_b(dir: &Path) {
    seed_conv_and_text("c-user-b", "B Room", "User B message").await;
    let cached_b = dir.join("media_cache").join("b_only.bin");
    fs::write(&cached_b, b"user-b-blob").expect("write b blob");
    delete_account("Password!2".to_owned())
        .await
        .expect("delete account B");
    assert!(!cached_b.exists());
    let rt = get_runtime().expect("rt");
    let conv_b = rt
        .storage()
        .reader()
        .get_conversation("c-user-b")
        .await
        .expect("c");
    assert!(conv_b.is_none());
    assert_eq!(rt.http().current_device_id(), None);
    assert!(rt.read_secret(KEY_REFRESH_TOKEN).expect("sec").is_none());
}

#[tokio::test]
async fn account_lifecycle_wipe_handles_logout_same_user_switch_user_and_delete_account() {
    let _lock = runtime_test_lock().lock().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let seen_second_login = Arc::new(Mutex::new(String::new()));
    let srv = tokio::spawn(serve_auth_lifecycle_mock(
        listener,
        Arc::clone(&seen_second_login),
    ));

    let dir = tempdir().expect("tempdir");
    init_storage_test_runtime(dir.path(), &format!("http://{addr}")).await;

    let sess_a = auth_login(LoginInput {
        identifier: "user_a".to_owned(),
        password: "Password!1".to_owned(),
    })
    .await
    .expect("login A");
    assert_eq!(sess_a.user.id, "u-a");
    seed_conv_and_text("c-user-a", "A Private", "User A secret message").await;
    let cached_a = dir.path().join("media_cache").join("a_only.bin");
    fs::create_dir_all(dir.path().join("media_cache")).expect("mkdir");
    fs::write(&cached_a, b"user-a-blob").expect("write a blob");

    auth_logout().await.expect("logout A");
    assert_logout_clears_session_but_keeps_owner("u-a").await;

    let _ = auth_login(LoginInput {
        identifier: "user_a".to_owned(),
        password: "Password!1".to_owned(),
    })
    .await
    .expect("re-login A");
    assert!(!seen_second_login.lock().expect("lock").contains("dev-a"));
    assert!(
        get_runtime()
            .expect("rt")
            .storage()
            .reader()
            .get_conversation("c-user-a")
            .await
            .expect("c")
            .is_some()
    );

    auth_logout().await.expect("logout A again");
    assert_user_b_switched_cleanly(&cached_a).await;
    assert_delete_account_wipes_user_b(dir.path()).await;

    drop(srv);
    shutdown_runtime().await.expect("shutdown");
}

#[tokio::test]
async fn invalid_staging_dir_path_is_rejected_by_inspect_and_cleanup() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    init_storage_test_runtime(dir.path(), "http://127.0.0.1:9").await;

    let wrong_name = dir.path().join("not_media_staging");
    let inspect_err =
        inspect_storage_breakdown(None, Some(wrong_name.to_string_lossy().into_owned()))
            .await
            .expect_err("inspect must reject invalid staging dir");
    assert_eq!(inspect_err.code, CoreErrorCode::InvalidInput);

    let cleanup_err = execute_storage_cleanup(StorageCleanupPlanDto {
        clean_orphans_and_temp: true,
        clean_recoverable_media_under_14d: false,
        clean_local_only_media_over_14d: false,
        explicit_permanent_loss_ack: false,
        optimize_sqlite_in_place: false,
        conversation_id_filter: None,
        staging_dir_path: Some(dir.path().join("db").to_string_lossy().into_owned()),
    })
    .await
    .expect_err("cleanup must reject db_dir as staging dir");
    assert_eq!(cleanup_err.code, CoreErrorCode::InvalidInput);

    let cancel_err =
        cancel_media_transfer("../evil".to_owned()).expect_err("cancel must reject traversal id");
    assert_eq!(cancel_err.code, CoreErrorCode::InvalidInput);

    shutdown_runtime().await.expect("shutdown");
}

async fn assert_pinned_breakdown_and_cleanup_protect(staged_path: &Path, thumb_path: &Path) {
    let bd = inspect_storage_breakdown(Some(100 * 1024 * 1024), None)
        .await
        .expect("breakdown");
    assert!(bd.images_bytes > 0 && bd.thumbnails_bytes > 0);
    assert_eq!(
        (bd.recoverable_under_14d_bytes, bd.local_only_over_14d_bytes),
        (0, 0)
    );
    assert_eq!(bd.per_conversation.len(), 1);
    assert_eq!(
        (
            bd.per_conversation[0].recoverable_under_14d_bytes,
            bd.per_conversation[0].local_only_over_14d_bytes,
            bd.per_conversation[0].item_count
        ),
        (0, 0, 1)
    );
    assert!(bd.per_conversation[0].total_bytes > 0);

    let cleaned = execute_storage_cleanup(StorageCleanupPlanDto {
        clean_orphans_and_temp: true,
        clean_recoverable_media_under_14d: true,
        clean_local_only_media_over_14d: true,
        explicit_permanent_loss_ack: true,
        optimize_sqlite_in_place: false,
        conversation_id_filter: None,
        staging_dir_path: None,
    })
    .await
    .expect("cleanup");
    assert_eq!(
        (
            cleaned.freed_orphans_bytes,
            cleaned.freed_recoverable_media_bytes,
            cleaned.freed_local_only_media_bytes,
            cleaned.evicted_entries
        ),
        (0, 0, 0, 0)
    );
    assert!(staged_path.exists() && thumb_path.exists());
}

#[tokio::test]
async fn pinned_staged_outbox_media_is_protected_and_oversized_caption_rejects_before_staging() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    init_storage_test_runtime(dir.path(), "http://127.0.0.1:9").await;
    seed_conv_and_text("c-pin", "Pinned Room", "seed").await;

    let src_img = dir.path().join("staged_photo.png");
    let img = image::ImageBuffer::<image::Rgb<u8>, Vec<u8>>::from_fn(64, 64, |_, _| {
        image::Rgb([80, 120, 200])
    });
    img.save(&src_img).expect("save png");

    let cap_err = send_media_file_with_options(
        "c-pin".to_owned(),
        src_img.to_string_lossy().into_owned(),
        Some("a".repeat(16_385)),
        false,
    )
    .await
    .expect_err("caption > 16384 must fail");
    assert_eq!(cap_err.code, CoreErrorCode::PayloadTooLarge);
    let cache_dir = dir.path().join("media_cache");
    assert!(!cache_dir.exists() || fs::read_dir(&cache_dir).expect("dir").next().is_none());

    let msg = send_media_file_with_options(
        "c-pin".to_owned(),
        src_img.to_string_lossy().into_owned(),
        Some("pending offline".to_owned()),
        false,
    )
    .await
    .expect("stage offline media");
    let cli_id = msg.client_msg_id.expect("client_msg_id");
    let row = get_runtime()
        .expect("rt")
        .storage()
        .reader()
        .get_media_cache_by_id(&cli_id)
        .await
        .expect("q")
        .expect("staged cache row");
    assert!(row.pinned);
    assert_eq!(
        (row.origin_kind.as_str(), row.expires_at_ms),
        ("STAGED_OUTBOX", None)
    );
    let staged_path = PathBuf::from(row.local_path.expect("local_path"));
    let thumb_path = PathBuf::from(row.thumbnail_path.expect("thumb_path"));
    assert!(staged_path.exists() && thumb_path.exists());

    assert_pinned_breakdown_and_cleanup_protect(&staged_path, &thumb_path).await;
    shutdown_runtime().await.expect("shutdown");
}

async fn init_mobile_test_runtime(root: &Path, base_url: &str) {
    let cfg = CoreInitConfig {
        db_dir_path: root.join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: root.join("media_cache").to_string_lossy().into_owned(),
        server_base_url: base_url.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        platform: ClientPlatform::Android,
        app_version: "0.5.1".to_owned(),
        device_name: "wave51b-mobile-test".to_owned(),
        mobile_db_key_hex: None,
    };
    init_runtime(cfg).await.expect("init mobile runtime");
}

fn drain_secret_save_events(
    events_rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>,
) -> Vec<Option<String>> {
    let mut save_events = Vec::new();
    while let Ok(evt) = events_rx.try_recv() {
        if let CoreEvent::SecretStoreSaveRequested { refresh_token } = evt {
            save_events.push(refresh_token);
        }
    }
    save_events
}

#[tokio::test]
async fn mobile_account_switch_emits_secret_save_for_user_b_and_wipes_fresh_media_staging() {
    let _lock = runtime_test_lock().lock().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_auth_lifecycle_mock(
        listener,
        Arc::new(Mutex::new(String::new())),
    ));

    let dir = tempdir().expect("tempdir");
    let staging_dir = dir.path().join("media_staging");
    fs::create_dir_all(&staging_dir).expect("mkdir media_staging");
    let fresh_pick = staging_dir.join("fresh_under_1h.jpg");
    fs::write(&fresh_pick, b"sensitive-user-a-photo").expect("write fresh staging");
    init_mobile_test_runtime(dir.path(), &format!("http://{addr}")).await;

    let mut events_rx = subscribe_event_bus();
    let _ = auth_login(LoginInput {
        identifier: "user_a".to_owned(),
        password: "Password!1".to_owned(),
    })
    .await
    .expect("login A");
    let _ = inspect_storage_breakdown(None, Some(staging_dir.to_string_lossy().into_owned()))
        .await
        .expect("remember valid staging dir");
    while events_rx.try_recv().is_ok() {}

    let sess_b = auth_login(LoginInput {
        identifier: "user_b".to_owned(),
        password: "Password!2".to_owned(),
    })
    .await
    .expect("switch to user B");
    assert_eq!(sess_b.user.id, "u-b");
    assert!(!fresh_pick.exists(), "< 1h staging file must be wiped");

    let save_events = drain_secret_save_events(&mut events_rx);
    assert!(save_events.contains(&None));
    assert_eq!(save_events.last().and_then(|v| v.as_deref()), Some("ref-b"));
    assert_eq!(
        get_runtime()
            .expect("rt")
            .read_secret(KEY_REFRESH_TOKEN)
            .expect("sec")
            .map(|s| s.expose().to_owned())
            .as_deref(),
        Some("ref-b")
    );

    drop(srv);
    shutdown_runtime().await.expect("shutdown");
}

#[cfg(windows)]
#[test]
fn clear_directory_contents_removes_ntfs_junction_without_deleting_target_files() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("media_cache");
    let external_victim = dir.path().join("external_victim");
    fs::create_dir_all(&cache_dir).expect("mkdir cache");
    fs::create_dir_all(&external_victim).expect("mkdir victim");
    let canary = external_victim.join("canary.txt");
    fs::write(&canary, b"do-not-delete").expect("write canary");
    let local_blob = cache_dir.join("local.bin");
    fs::write(&local_blob, b"wipe-me").expect("write local");

    let junction = cache_dir.join("evil_junction");
    let created = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &junction.to_string_lossy(),
            &external_victim.to_string_lossy(),
        ])
        .output()
        .is_ok_and(|o| o.status.success());

    super::runtime_wipe::clear_directory_contents(&cache_dir).expect("clear cache dir");

    assert!(!local_blob.exists(), "regular cache file must be removed");
    if created {
        assert!(!junction.exists(), "junction entry must be removed");
    }
    assert!(
        canary.exists(),
        "external target file behind NTFS junction must NEVER be deleted"
    );
}

//! Unit tests for the `core-sdk` FRB v2 Control Plane API (`WP-10`, AAA pattern).

use std::sync::OnceLock;

use chrono::Utc;
use tempfile::TempDir;
use tokio::sync::Mutex;

use crate::storage::{ConversationRow, NewMessageRecord};
use crate::transport::{CoreErrorCode as TransportCode, TransportError};

use super::auth::{
    auth_change_password, auth_forgot_password, auth_login, auth_register, auth_reset_password,
    delete_account, revoke_device,
};
use super::calls::{
    call_answer, call_hangup, call_reject, call_send_ice_candidate, call_send_ice_restart,
    call_start_1to1, call_update_media_state, call_upgrade_to_sfu, get_ice_servers,
    handle_incoming_call_push, sfu_send_control, sfu_update_viewport,
};
use super::contacts::{block_user, create_invite, redeem_invite, report_abuse, unblock_user};
use super::conversations::{
    add_conversation_members, create_conversation, get_conversation_details, list_conversations,
    remove_member, update_conversation, update_member_role,
};
use super::dto::{
    AppLifecyclePhase, ClientPlatform, ConnectionStateDto, CoreEvent, CoreInitConfig, NetworkStatus,
};
use super::dto_auth::{
    AbuseReportInput, CreateInviteInput, InviteTypeDto, LoginInput, RegisterInput, UserProfileDto,
};
use super::dto_calls::{
    CallMediaKindDto, CallMediaStateDto, IceCandidateDto, IceServerDto, SfuJoinInfoDto,
};
use super::dto_chat::{
    CreateConversationInput, FtsSearchHitDto, MemberRoleDto, MessageDto, MessageTypeDto,
    PageDirectionDto,
};
use super::error::{CoreError, CoreErrorCode};
use super::media::{download_media_file, evict_media_cache_lru, send_media_file};
use super::messages::{
    edit_message, get_messages_page, mark_conversation_read, retry_outbox_message, revoke_message,
    search_messages_fts, send_text_message,
};
use super::runtime::{get_runtime, subscribe_event_bus};
use super::system::{
    export_diagnostic_logs, init_core_sdk, on_app_lifecycle_changed, on_network_changed,
    run_idle_maintenance, set_mobile_secret_tokens, shutdown_core_sdk,
};

pub(super) fn runtime_test_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn sample_config(dir: &TempDir, platform: ClientPlatform) -> CoreInitConfig {
    CoreInitConfig {
        db_dir_path: dir.path().join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: dir.path().join("media").to_string_lossy().into_owned(),
        server_base_url: "http://127.0.0.1:9".to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        platform,
        app_version: "0.1.0".to_owned(),
        device_name: "test-device".to_owned(),
        mobile_db_key_hex: Some("a".repeat(64)),
    }
}

async fn seed_vietnamese_conversation(conv_id: &str) {
    let now_ms = Utc::now().timestamp_millis();
    let rt = get_runtime().expect("runtime active");
    rt.storage()
        .writer()
        .upsert_conversation(ConversationRow {
            id: conv_id.to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Đồng bộ dự án".to_owned()),
            avatar_media_id: None,
            my_role: "OWNER".to_owned(),
            current_epoch: 1,
            server_head_seq: 1,
            last_read_seq_id: 0,
            unread_count: 1,
            muted_until_ms: None,
            last_message_preview: Some("hello".to_owned()),
            last_message_at_ms: Some(now_ms),
            updated_at_ms: now_ms,
        })
        .await
        .expect("seed conversation");
    let _ = rt
        .storage()
        .writer()
        .insert_message(NewMessageRecord {
            server_msg_id: Some("srv-1".to_owned()),
            client_msg_id: "cli-1".to_owned(),
            conversation_id: conv_id.to_owned(),
            timeline_epoch: 1,
            seq_id: Some(1),
            seq_sub_order: 0,
            sender_id: "user-1".to_owned(),
            msg_type: "TEXT".to_owned(),
            body_text: Some("ĐỒNG BỘ dữ liệu tiếng Việt không dấu".to_owned()),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: now_ms - 1000,
        })
        .await
        .expect("seed message");
}

#[test]
fn core_error_code_all_17_variants_round_trip_with_transport() {
    // Arrange
    let codes = CoreErrorCode::ALL;

    // Act & Assert
    assert_eq!(codes.len(), 17);
    for code in codes {
        let transport_code = code.to_transport();
        assert_eq!(CoreErrorCode::from_transport(transport_code), code);
        assert_eq!(code.is_retryable(), transport_code.is_retryable());
        assert_eq!(code.user_hint_key(), transport_code.user_hint_key());
        assert!(!code.user_hint_key().is_empty());
    }

    let err = TransportError::new(TransportCode::RateLimited, "slow down")
        .with_retry_after_ms(Some(5_000));
    let mapped = CoreError::from(err);
    assert_eq!(mapped.code, CoreErrorCode::RateLimited);
    assert!(mapped.is_retryable);
    assert_eq!(mapped.retry_after_ms, Some(5_000));
    assert_eq!(mapped.user_hint_key, "error.common.rate_limited");
}

#[test]
fn zero_pii_debug_redacts_auth_and_config_secrets() {
    // Arrange
    let dir = TempDir::new().expect("tempdir");
    let cfg = sample_config(&dir, ClientPlatform::Android);
    let reg = RegisterInput {
        username: "alice".to_owned(),
        email: "alice@secret.example".to_owned(),
        password: "SuperSecretPassword!123".to_owned(),
        display_name: "Alice".to_owned(),
        invite_code: None,
    };
    let login = LoginInput {
        identifier: "alice@secret.example".to_owned(),
        password: "SuperSecretPassword!123".to_owned(),
    };
    let profile = UserProfileDto {
        id: "u1".to_owned(),
        username: "alice".to_owned(),
        display_name: "Alice".to_owned(),
        email: Some("alice@secret.example".to_owned()),
        avatar_media_id: None,
    };
    let secret_evt = CoreEvent::SecretStoreSaveRequested {
        refresh_token: Some("raw-refresh-token-xyz".to_owned()),
    };

    // Act
    let out = format!("{cfg:?} {reg:?} {login:?} {profile:?} {secret_evt:?}");

    // Assert
    for leaked in [
        "aaaaaaaaaaaaaaaa",
        "alice@secret.example",
        "SuperSecretPassword!123",
        "raw-refresh-token-xyz",
    ] {
        assert!(!out.contains(leaked), "PII leaked: {leaked}");
    }
    assert!(out.contains("[REDACTED]"));
}

#[test]
fn zero_pii_debug_redacts_messages_fts_and_call_signaling() {
    // Arrange
    let msg = MessageDto {
        local_rowid: 1,
        server_msg_id: None,
        client_msg_id: Some("c1".to_owned()),
        conversation_id: "conv1".to_owned(),
        sender_id: "u1".to_owned(),
        msg_type: MessageTypeDto::Text,
        timeline_epoch: 1,
        seq_id: None,
        seq_sub_order: 0,
        body_text: Some("TopSecretMessageBody".to_owned()),
        media_id: None,
        media: None,
        reply_to_msg_id: None,
        send_status: "SENDING".to_owned(),
        created_at_ms: 1000,
        edited_at_ms: None,
        revoked_at_ms: None,
        system_event: None,
        marker_kind: None,
    };
    let hit = FtsSearchHitDto {
        local_rowid: 1,
        conversation_id: "conv1".to_owned(),
        snippet: "<b>TopSecretSnippet</b>".to_owned(),
        created_at_ms: 1000,
        server_msg_id: None,
        sender_id: None,
    };
    let ice_srv = IceServerDto {
        urls: vec!["turns:turn.example:443".to_owned()],
        username: Some("123:u1".to_owned()),
        credential: Some("hmac-secret-cred".to_owned()),
    };
    let cand = IceCandidateDto {
        candidate: "candidate:1 1 UDP 2122252543 192.168.1.42 54321 typ host".to_owned(),
        sdp_mid: "0".to_owned(),
        sdp_mline_index: 0,
    };
    let sfu = SfuJoinInfoDto {
        call_id: "c1".to_owned(),
        room_id: "r1".to_owned(),
        sfu_endpoint: "wss://sfu.example".to_owned(),
        call_join_token: "eyJ.secret.jwt".to_owned(),
        expires_in_secs: 300,
        participant_user_ids: vec!["u1".to_owned(), "u2".to_owned(), "u3".to_owned()],
        can_publish: true,
        can_screen_share: true,
    };

    // Act
    let out = format!("{msg:?} {hit:?} {ice_srv:?} {cand:?} {sfu:?}");

    // Assert
    for leaked in [
        "TopSecretMessageBody",
        "TopSecretSnippet",
        "hmac-secret-cred",
        "192.168.1.42",
        "eyJ.secret.jwt",
    ] {
        assert!(!out.contains(leaked), "PII leaked: {leaked}");
    }
    assert!(out.contains("[REDACTED]"));
}

#[tokio::test]
async fn uninitialized_runtime_returns_typed_error_without_panicking() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let _ = shutdown_core_sdk().await;

    // Act
    let err = list_conversations(20, None)
        .await
        .expect_err("must fail before init");

    // Assert
    assert_eq!(err.code, CoreErrorCode::ServiceUnavailable);
    assert!(!err.is_retryable);
}

#[tokio::test]
async fn local_first_chat_pagination_and_fts_vi_norm_flow() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    let cfg = sample_config(&temp, ClientPlatform::Windows);
    let mut rx = subscribe_event_bus();
    init_core_sdk(cfg).await.expect("init_core_sdk");
    assert_eq!(
        rx.recv().await.expect("init event"),
        CoreEvent::ConnectionStateChanged {
            state: ConnectionStateDto::Offline
        }
    );
    seed_vietnamese_conversation("conv-vi-1").await;

    // Act
    let convs = list_conversations(20, None)
        .await
        .expect("list_conversations");
    let sent = send_text_message("conv-vi-1".to_owned(), "Tin nhắn đồng hồ".to_owned(), None)
        .await
        .expect("send_text_message");
    let page = get_messages_page("conv-vi-1".to_owned(), None, PageDirectionDto::Before, 50)
        .await
        .expect("get_messages_page");
    let hits = search_messages_fts("dong bo".to_owned(), Some("conv-vi-1".to_owned()), 20, 0)
        .await
        .expect("fts search");
    let empty_hits = search_messages_fts("*** --- ???".to_owned(), None, 20, 0)
        .await
        .expect("punctuation fts");

    // Assert
    assert_eq!(convs.len(), 1);
    assert_eq!(convs[0].my_role, Some(MemberRoleDto::Owner));
    assert_eq!(sent.send_status, "SENDING");
    assert_eq!(page.len(), 2);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].server_msg_id.as_deref(), Some("srv-1"));
    assert!(empty_hits.is_empty());

    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn outbox_mutations_read_receipts_maintenance_and_diagnostics_flow() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Windows))
        .await
        .expect("init");
    seed_vietnamese_conversation("conv-vi-2").await;
    let sent = send_text_message("conv-vi-2".to_owned(), "Tin bí mật".to_owned(), None)
        .await
        .expect("send");

    // Act
    retry_outbox_message(sent.client_msg_id.expect("client_msg_id"))
        .await
        .expect("retry");
    let missing = retry_outbox_message("missing".to_owned())
        .await
        .expect_err("missing retry");
    edit_message(
        "conv-vi-2".to_owned(),
        "srv-1".to_owned(),
        "Đã sửa".to_owned(),
    )
    .await
    .expect("edit");
    revoke_message("conv-vi-2".to_owned(), "srv-1".to_owned())
        .await
        .expect("revoke");
    mark_conversation_read("conv-vi-2".to_owned(), 1)
        .await
        .expect("mark read");
    on_app_lifecycle_changed(AppLifecyclePhase::Background)
        .await
        .expect("bg");
    on_network_changed(NetworkStatus::Offline)
        .await
        .expect("offline");
    let maint = run_idle_maintenance().await.expect("maint");
    let freed = evict_media_cache_lru(0).await.expect("evict");
    let diag_path = temp
        .path()
        .join("diag/report.json")
        .to_string_lossy()
        .into_owned();
    let exported = export_diagnostic_logs(diag_path.clone())
        .await
        .expect("export");
    let body = tokio::fs::read_to_string(&diag_path).await.expect("read");

    // Assert
    assert_eq!(missing.code, CoreErrorCode::NotFound);
    assert!(maint.wal_checkpointed);
    assert_eq!(freed, 0);
    assert_eq!(exported, diag_path);
    assert!(body.contains("\"service\": \"core-sdk\""));
    assert!(!body.contains("Tin bí mật"));

    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn phase2_call_stubs_and_mobile_hydration_return_expected_results() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Ios))
        .await
        .expect("init ios");
    set_mobile_secret_tokens(Some("refresh-token-initial".to_owned())).expect("hydrate");
    set_mobile_secret_tokens(None).expect("clear");

    // Act: without active WS or reachable HTTP server, Phase 2 APIs return ServiceUnavailable
    let codes = [
        get_ice_servers().await.expect_err("ice").code,
        call_start_1to1("c1".to_owned(), CallMediaKindDto::Video, "v=0".to_owned())
            .await
            .expect_err("start")
            .code,
        call_answer("call1".to_owned(), "v=0".to_owned())
            .await
            .expect_err("answer")
            .code,
        call_reject("call1".to_owned(), "DECLINED".to_owned())
            .await
            .expect_err("reject")
            .code,
        call_hangup("call1".to_owned(), "NORMAL".to_owned())
            .await
            .expect_err("hangup")
            .code,
        call_send_ice_candidate(
            "call1".to_owned(),
            IceCandidateDto {
                candidate: "cand".to_owned(),
                sdp_mid: "0".to_owned(),
                sdp_mline_index: 0,
            },
        )
        .await
        .expect_err("cand")
        .code,
        call_send_ice_restart("call1".to_owned(), "v=0".to_owned(), false)
            .await
            .expect_err("restart")
            .code,
        call_update_media_state(
            "call1".to_owned(),
            CallMediaStateDto {
                mic_muted: false,
                camera_enabled: true,
                screen_share_active: false,
                audio_first_fallback_active: false,
            },
        )
        .await
        .expect_err("state")
        .code,
    ];

    // Assert
    assert!(
        codes
            .iter()
            .all(|c| *c == CoreErrorCode::ServiceUnavailable)
    );
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn phase3_sfu_and_safety_stubs_return_typed_errors() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Android))
        .await
        .expect("init android");

    // Act: SFU + Phase 2 safety APIs return ServiceUnavailable offline without active WS/session
    let codes = [
        call_upgrade_to_sfu("call1".to_owned(), vec!["u3".to_owned()])
            .await
            .expect_err("upgrade")
            .code,
        sfu_send_control("r1".to_owned(), "JOIN".to_owned(), "{}".to_owned())
            .await
            .expect_err("ctrl")
            .code,
        sfu_update_viewport("r1".to_owned(), vec![], false)
            .await
            .expect_err("viewport")
            .code,
        delete_account("pw".to_owned())
            .await
            .expect_err("delete")
            .code,
        report_abuse(AbuseReportInput {
            target_user_id: Some("u2".to_owned()),
            conversation_id: None,
            message_id: None,
            reason_code: "SPAM".to_owned(),
            details: None,
        })
        .await
        .expect_err("report")
        .code,
    ];

    // Assert
    assert!(
        codes
            .iter()
            .all(|c| *c == CoreErrorCode::ServiceUnavailable)
    );
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn handle_incoming_call_push_filters_stale_and_emits_fresh_event() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    let mut rx = subscribe_event_bus();
    init_core_sdk(sample_config(&temp, ClientPlatform::Android))
        .await
        .expect("init");
    let now_ms = Utc::now().timestamp_millis();

    // Act 1: stale push (> 45_000 ms old) must be dropped without activating CallFsm
    handle_incoming_call_push(
        "call-stale-1".to_owned(),
        "conv-1".to_owned(),
        "u-caller".to_owned(),
        "Alice".to_owned(),
        CallMediaKindDto::Audio,
        now_ms - 50_000,
        None,
    )
    .await
    .expect("stale push ok");
    let has_active_after_stale = get_runtime().expect("rt").call_state().has_active_call();

    // Act 2: fresh push hydrates CallFsm and emits INCOMING_INVITE
    handle_incoming_call_push(
        "call-fresh-1".to_owned(),
        "conv-1".to_owned(),
        "u-caller".to_owned(),
        "Alice".to_owned(),
        CallMediaKindDto::Video,
        now_ms - 1_000,
        Some("v=0-offer".to_owned()),
    )
    .await
    .expect("fresh push ok");
    let has_active_after_fresh = get_runtime().expect("rt").call_state().has_active_call();

    let mut saw_stale = false;
    let mut saw_invite = false;
    while let Ok(evt) = rx.try_recv() {
        if let CoreEvent::CallSignalReceived { event } = evt {
            if event.call_id == "call-stale-1" && event.event_type == "STALE_DROPPED" {
                saw_stale = true;
            }
            if event.call_id == "call-fresh-1"
                && event.event_type == "INCOMING_INVITE"
                && event.payload_json.contains("v=0-offer")
            {
                saw_invite = true;
            }
        }
    }

    // Assert
    assert!(!has_active_after_stale);
    assert!(has_active_after_fresh);
    assert!(saw_stale);
    assert!(saw_invite);
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn auth_and_contacts_validation_rejects_empty_inputs() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    let mut bad_cfg = sample_config(&temp, ClientPlatform::Linux);
    bad_cfg.db_dir_path = " ".to_owned();

    // Act
    let init_err = init_core_sdk(bad_cfg).await.expect_err("bad cfg");
    init_core_sdk(sample_config(&temp, ClientPlatform::Linux))
        .await
        .expect("init");
    let codes = [
        init_err.code,
        auth_register(RegisterInput {
            username: String::new(),
            email: "a@b.c".to_owned(),
            password: "pw".to_owned(),
            display_name: "A".to_owned(),
            invite_code: None,
        })
        .await
        .expect_err("reg")
        .code,
        auth_login(LoginInput {
            identifier: String::new(),
            password: "pw".to_owned(),
        })
        .await
        .expect_err("login")
        .code,
        auth_change_password(String::new(), "new".to_owned())
            .await
            .expect_err("cpw")
            .code,
        auth_forgot_password(" ".to_owned())
            .await
            .expect_err("fpw")
            .code,
        auth_reset_password(String::new(), "new".to_owned())
            .await
            .expect_err("rpw")
            .code,
        revoke_device(String::new()).await.expect_err("dev").code,
        block_user(String::new()).await.expect_err("blk").code,
        unblock_user(String::new()).await.expect_err("unblk").code,
        create_invite(CreateInviteInput {
            invite_type: InviteTypeDto::DirectContact,
            conversation_id: None,
            max_uses: None,
            expires_in_hours: 0,
        })
        .await
        .expect_err("inv")
        .code,
        redeem_invite(String::new()).await.expect_err("redeem").code,
    ];

    // Assert
    assert!(codes.iter().all(|c| *c == CoreErrorCode::InvalidInput));
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn conversations_and_media_validation_rejects_empty_inputs() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Macos))
        .await
        .expect("init");

    // Act
    let codes = [
        create_conversation(CreateConversationInput {
            is_group: false,
            title: None,
            member_user_ids: vec![],
        })
        .await
        .expect_err("create")
        .code,
        get_conversation_details(String::new())
            .await
            .expect_err("details")
            .code,
        update_conversation(String::new(), None, None)
            .await
            .expect_err("update")
            .code,
        add_conversation_members("c1".to_owned(), vec![])
            .await
            .expect_err("add")
            .code,
        update_member_role(String::new(), "u1".to_owned(), MemberRoleDto::Admin)
            .await
            .expect_err("role")
            .code,
        remove_member(String::new(), "u1".to_owned(), None)
            .await
            .expect_err("remove")
            .code,
        send_media_file(String::new(), "a.png".to_owned(), None)
            .await
            .expect_err("send_media")
            .code,
        download_media_file(String::new())
            .await
            .expect_err("dl_media")
            .code,
    ];

    // Assert
    assert!(codes.iter().all(|c| *c == CoreErrorCode::InvalidInput));
    shutdown_core_sdk().await.expect("shutdown");
}

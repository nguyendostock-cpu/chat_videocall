//! Local-first chat, FTS5 `vi_norm`, outbox mutations, maintenance, diagnostics, and push tests.

use chrono::Utc;
use tempfile::TempDir;

use super::super::calls::handle_incoming_call_push;
use super::super::conversations::list_conversations;
use super::super::dto::{
    AppLifecyclePhase, ClientPlatform, ConnectionStateDto, CoreEvent, NetworkStatus,
};
use super::super::dto_calls::CallMediaKindDto;
use super::super::dto_chat::{MemberRoleDto, PageDirectionDto};
use super::super::error::CoreErrorCode;
use super::super::media::evict_media_cache_lru;
use super::super::messages::{
    edit_message, get_messages_page, mark_conversation_read, retry_outbox_message, revoke_message,
    search_messages_fts, send_text_message,
};
use super::super::runtime::{get_runtime, subscribe_event_bus};
use super::super::system::{
    export_diagnostic_logs, init_core_sdk, on_app_lifecycle_changed, on_network_changed,
    run_idle_maintenance, shutdown_core_sdk,
};
use super::fixtures::{runtime_test_lock, sample_config, seed_vietnamese_conversation};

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

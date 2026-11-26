//! Local-first chat, FTS5 `vi_norm`, outbox mutations, maintenance, diagnostics, and push tests.

use chrono::Utc;
use tempfile::TempDir;

use crate::storage::{ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile};
use crate::transport::{
    ConversationDetailResponse, ConversationMemberResponse, ConversationSummaryResponse,
};

use super::super::calls::handle_incoming_call_push;
use super::super::conversation_sync::{
    cache_conversation_member, conversation_row_changed, persist_conversation_detail,
};
use super::super::conversations::list_conversations;
use super::super::dto::{
    AppLifecyclePhase, ClientPlatform, ConnectionStateDto, CoreEvent, NetworkStatus,
};
use super::super::dto_calls::CallMediaKindDto;
use super::super::dto_chat::{MemberRoleDto, PageDirectionDto};
use super::super::error::CoreErrorCode;
use super::super::mappers::merge_remote_summary_row;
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

#[tokio::test]
async fn send_text_and_mark_read_emit_conversation_upserted_events() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Windows))
        .await
        .expect("init");
    seed_vietnamese_conversation("conv-ev-1").await;
    let mut rx = subscribe_event_bus();

    // Act
    let _ = send_text_message("conv-ev-1".to_owned(), "Tin nhắn mới nhất".to_owned(), None)
        .await
        .expect("send");
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    let mut saw_preview_update = false;
    while let Ok(ev) = rx.try_recv() {
        if let CoreEvent::ConversationUpserted { conversation } = ev
            && conversation.id == "conv-ev-1"
            && conversation.last_message_preview.as_deref() == Some("Tin nhắn mới nhất")
        {
            saw_preview_update = true;
        }
    }

    mark_conversation_read("conv-ev-1".to_owned(), 2)
        .await
        .expect("mark read");
    let mut saw_unread_zero = false;
    while let Ok(ev) = rx.try_recv() {
        if let CoreEvent::ConversationUpserted { conversation } = ev
            && conversation.id == "conv-ev-1"
            && conversation.unread_count == 0
        {
            saw_unread_zero = true;
        }
    }

    // Assert
    assert!(saw_preview_update);
    assert!(saw_unread_zero);
    shutdown_core_sdk().await.expect("shutdown");
}

#[test]
fn conversation_row_changed_ignores_updated_at_and_detects_metadata_diff() {
    let base = ConversationRow {
        id: "conv-grp-1".to_owned(),
        conv_type: "GROUP".to_owned(),
        title: Some("Backend Team".to_owned()),
        avatar_media_id: Some("media-av-1".to_owned()),
        my_role: "OWNER".to_owned(),
        current_epoch: 1,
        server_head_seq: 10,
        last_read_seq_id: 8,
        unread_count: 2,
        muted_until_ms: None,
        last_message_preview: Some("hello".to_owned()),
        last_message_at_ms: Some(1_700_000_000_000),
        updated_at_ms: 1_700_000_000_000,
    };

    assert!(conversation_row_changed(None, &base));

    let same_only_timestamp = ConversationRow {
        updated_at_ms: base.updated_at_ms + 60_000,
        ..base.clone()
    };
    assert!(!conversation_row_changed(Some(&base), &same_only_timestamp));

    let mut mutated = base.clone();
    mutated.title = Some("Backend Core".to_owned());
    assert!(conversation_row_changed(Some(&base), &mutated));

    let mut role_changed = base.clone();
    role_changed.my_role = "ADMIN".to_owned();
    assert!(conversation_row_changed(Some(&base), &role_changed));

    let mut seq_changed = base.clone();
    seq_changed.server_head_seq = 11;
    assert!(conversation_row_changed(Some(&base), &seq_changed));
}

fn sample_group_detail(conv_id: &str, title: &str) -> ConversationDetailResponse {
    ConversationDetailResponse {
        summary: ConversationSummaryResponse {
            id: conv_id.to_owned(),
            conv_type: "GROUP".to_owned(),
            title: Some(title.to_owned()),
            avatar_media_id: Some("media-av-1".to_owned()),
            my_role: Some("OWNER".to_owned()),
            timeline_epoch: Some(1),
            head_seq_id: Some(5),
            last_read_seq_id: Some(5),
            unread_count: Some(0),
            last_message_at: Some("2026-01-01T00:00:00Z".to_owned()),
            created_at: Some("2026-01-01T00:00:00Z".to_owned()),
        },
        members: vec![ConversationMemberResponse {
            user_id: "u-owner".to_owned(),
            username: Some("owner".to_owned()),
            display_name: Some("Group Owner".to_owned()),
            avatar_media_id: None,
            role: "OWNER".to_owned(),
        }],
    }
}

fn drain_upserted_titles(
    rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>,
    conv_id: &str,
) -> Vec<String> {
    let mut titles = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let CoreEvent::ConversationUpserted { conversation } = ev
            && conversation.id == conv_id
        {
            titles.push(conversation.title);
        }
    }
    titles
}

#[tokio::test]
async fn persist_conversation_detail_suppresses_redundant_upserted_events() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Windows))
        .await
        .expect("init");
    let rt = get_runtime().expect("runtime");
    let mut rx = subscribe_event_bus();
    let now_ms = Utc::now().timestamp_millis();
    let detail = sample_group_detail("conv-grp-sync-1", "Sprint Review");

    // Act 1: first persist inserts a new row -> emits exactly 1 ConversationUpserted event.
    persist_conversation_detail(&rt, &detail, now_ms)
        .await
        .expect("first persist");
    let first_events = drain_upserted_titles(&mut rx, "conv-grp-sync-1");

    // Act 2: repeated persist with identical metadata (newer updated_at_ms) -> 0 events.
    persist_conversation_detail(&rt, &detail, now_ms + 5_000)
        .await
        .expect("repeat persist 1");
    persist_conversation_detail(&rt, &detail, now_ms + 10_000)
        .await
        .expect("repeat persist 2");
    let repeat_events = drain_upserted_titles(&mut rx, "conv-grp-sync-1");

    // Act 3: metadata change (title updated) -> emits exactly 1 ConversationUpserted event.
    let changed_detail = sample_group_detail("conv-grp-sync-1", "Sprint Review v2");
    persist_conversation_detail(&rt, &changed_detail, now_ms + 15_000)
        .await
        .expect("changed persist");
    let changed_events = drain_upserted_titles(&mut rx, "conv-grp-sync-1");

    // Assert
    assert_eq!(first_events, vec!["Sprint Review".to_owned()]);
    assert!(repeat_events.is_empty());
    assert_eq!(changed_events, vec!["Sprint Review v2".to_owned()]);
    shutdown_core_sdk().await.expect("shutdown");
}

async fn seed_dirty_mumuplayer_db(temp: &TempDir) {
    let db_path = temp.path().join("db").join("chat_core.db");
    let pre = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop))
        .open_storage()
        .expect("pre open");
    let dirty_json = r#"{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","duration_secs":45,"ended_at_ms":1774500000000,"media_kind":"audio","o…"#;
    pre.writer()
        .upsert_conversation(ConversationRow {
            id: "conv-dirty".to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("dove02".to_owned()),
            avatar_media_id: None,
            my_role: "MEMBER".to_owned(),
            current_epoch: 1,
            server_head_seq: 1,
            last_read_seq_id: 1,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: Some(dirty_json.to_owned()),
            last_message_at_ms: Some(1_700_000_000_000),
            updated_at_ms: 1_700_000_000_000,
        })
        .await
        .expect("seed dirty");
    pre.writer().shutdown().await.expect("pre shutdown");
}

fn sample_renamed_summary(conv_id: &str, title: &str) -> ConversationSummaryResponse {
    ConversationSummaryResponse {
        id: conv_id.to_owned(),
        conv_type: "GROUP".to_owned(),
        title: Some(title.to_owned()),
        avatar_media_id: None,
        my_role: Some("OWNER".to_owned()),
        timeline_epoch: Some(1),
        head_seq_id: Some(1),
        last_read_seq_id: Some(1),
        unread_count: Some(0),
        last_message_at: None,
        created_at: None,
    }
}

#[tokio::test]
async fn init_core_sdk_heals_legacy_dirty_preview_synchronously_and_caches_added_members() {
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    seed_dirty_mumuplayer_db(&temp).await;

    init_core_sdk(sample_config(&temp, ClientPlatform::Windows))
        .await
        .expect("init");
    let convs = list_conversations(20, None).await.expect("list");
    assert_eq!(convs.len(), 1);
    assert_eq!(
        convs[0].last_message_preview.as_deref(),
        Some("\u{001F}p1|call|audio|completed|unk|45")
    );

    let rt = get_runtime().expect("rt");
    let existing = rt
        .storage()
        .reader()
        .get_conversation("conv-dirty")
        .await
        .expect("read");
    let renamed = merge_remote_summary_row(
        existing,
        &sample_renamed_summary("conv-dirty", "Renamed Group"),
        None,
        None,
        1_700_000_001_000,
    );
    assert_eq!(renamed.title.as_deref(), Some("Renamed Group"));
    assert_eq!(
        renamed.last_message_preview.as_deref(),
        Some("\u{001F}p1|call|audio|completed|unk|45")
    );

    cache_conversation_member(
        &rt,
        "conv-dirty",
        &ConversationMemberResponse {
            user_id: "u-added-1".to_owned(),
            username: Some("minh".to_owned()),
            display_name: Some("Minh Nguyen".to_owned()),
            avatar_media_id: None,
            role: "MEMBER".to_owned(),
        },
        1_700_000_002_000,
    )
    .await
    .expect("cache member");
    let cached_user = rt
        .storage()
        .reader()
        .get_user_cache("u-added-1")
        .await
        .expect("q")
        .expect("row");
    assert_eq!(cached_user.display_name, "Minh Nguyen");
    shutdown_core_sdk().await.expect("shutdown");
}

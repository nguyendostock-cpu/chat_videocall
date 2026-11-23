//! Live `GapDetected` delta fill, conversation/block sync events, and mobile background/`ForceLogout` tests.

use std::time::Duration;

use futures_util::StreamExt as _;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::secrets::SecretString;
use crate::storage::{ConversationRow, SyncStateRow};
use crate::transport::AdaptiveHeartbeatConfig;
use crate::transport::ws_client::decode_envelope_async;

use super::super::dto::{AppLifecyclePhase, ClientPlatform, ConnectionStateDto, CoreEvent};
use super::super::dto_chat::PageDirectionDto;
use super::super::error::CoreErrorCode;
use super::super::messages::get_messages_page;
use super::super::runtime::{CoreRuntime, META_CURRENT_USER_ID, get_runtime, subscribe_event_bus};
use super::super::system::{
    init_core_sdk, on_app_lifecycle_changed, set_mobile_secret_tokens, shutdown_core_sdk,
};
use super::super::tests::mock_wire::{
    accept_ws_hello, accept_ws_hello_and_sync, make_live_cfg, recv_ws_binary, send_ws_body,
    wait_for_conn_state, wait_for_event,
};
use super::super::tests::runtime_test_lock;

#[tokio::test]
async fn ws_live_gap_detected_fills_delta_and_applies_conv_and_block_events() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let ws_task = tokio::spawn(run_live_gap_and_events_mock_ws(ws_listener));

    let dir = TempDir::new().expect("tempdir");
    let cfg = make_live_cfg(
        &dir,
        ClientPlatform::Ios,
        "http://127.0.0.1:9",
        &format!("ws://{ws_addr}/v1/ws"),
        "0.1.0",
        "resilience-test",
    );
    let mut rx = subscribe_event_bus();
    init_core_sdk(cfg).await.expect("init");
    let rt = get_runtime().expect("rt");
    rt.persist_session_identity("u1", "dev-live")
        .await
        .expect("persist");
    rt.http().set_session_credentials(
        Some(SecretString::new("jwt-live-1")),
        Some("dev-live".to_owned()),
    );
    seed_live_room(&rt, "room-live", 2).await;

    // Act
    rt.spawn_connect_ws_if_ready();
    let _ = wait_for_event(&mut rx, |e| {
        matches!(e, CoreEvent::UserBlockSynced { user_id, is_blocked: true } if user_id == "u-blocked-9")
    })
    .await;
    ws_task.await.expect("ws task");

    let page = get_messages_page("room-live".to_owned(), None, PageDirectionDto::Before, 10)
        .await
        .expect("messages page");
    let sync_state = rt
        .storage()
        .reader()
        .get_sync_state("room-live")
        .await
        .expect("sync")
        .expect("present");
    let convs = rt
        .storage()
        .reader()
        .list_conversations(10, None)
        .await
        .expect("convs");
    let blocked = rt
        .storage()
        .reader()
        .get_user_cache("u-blocked-9")
        .await
        .expect("blocked")
        .expect("present");

    // Assert
    let seqs: Vec<Option<u64>> = page.iter().map(|m| m.seq_id).collect();
    assert_eq!(seqs, vec![Some(5), Some(4), Some(3)]);
    assert_eq!(sync_state.local_last_seq, 5);
    assert_eq!(convs[0].title.as_deref(), Some("Updated Group Title"));
    assert!(blocked.is_blocked);
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn ws_force_logout_clears_local_meta_and_mobile_background_closes_ws() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let ws_task = tokio::spawn(run_mobile_bg_and_force_logout_mock_ws(ws_listener));
    let dir = TempDir::new().expect("tempdir");
    let cfg = make_live_cfg(
        &dir,
        ClientPlatform::Android,
        "http://127.0.0.1:9",
        &format!("ws://{ws_addr}/v1/ws"),
        "0.1.0",
        "resilience-test",
    );
    let mut rx = subscribe_event_bus();
    init_core_sdk(cfg).await.expect("init android");
    let rt = get_runtime().expect("rt");
    rt.ws_supervisor()
        .set_heartbeat_override(fast_bg_heartbeat());
    rt.persist_session_identity("u-mobile-1", "dev-android-1")
        .await
        .expect("persist");
    set_mobile_secret_tokens(Some("rt-android-1".to_owned())).expect("hydrate");
    rt.http().set_session_credentials(
        Some(SecretString::new("jwt-bg-1")),
        Some("dev-android-1".to_owned()),
    );

    // Act
    rt.spawn_connect_ws_if_ready();
    wait_for_conn_state(&mut rx, ConnectionStateDto::Connected).await;
    on_app_lifecycle_changed(AppLifecyclePhase::Background)
        .await
        .expect("background");
    wait_for_conn_state(&mut rx, ConnectionStateDto::Offline).await;
    let ws_after_bg = rt.current_ws().await;

    on_app_lifecycle_changed(AppLifecyclePhase::Foreground)
        .await
        .expect("foreground");
    let force_ev = wait_for_event(&mut rx, |e| {
        matches!(
            e,
            CoreEvent::ForceLoggedOut {
                code: CoreErrorCode::SessionRevoked,
                ..
            }
        )
    })
    .await;
    ws_task.await.expect("ws task");
    let meta_after = rt
        .storage()
        .reader()
        .get_local_meta(META_CURRENT_USER_ID)
        .await
        .expect("meta");

    // Assert
    assert!(ws_after_bg.is_none());
    assert!(matches!(force_ev, CoreEvent::ForceLoggedOut { .. }));
    assert!(meta_after.is_none());
    assert!(rt.current_user_id().is_none());
    assert!(rt.current_ws().await.is_none());
    shutdown_core_sdk().await.expect("shutdown");
}

async fn seed_live_room(rt: &CoreRuntime, room_id: &str, local_seq: i64) {
    rt.storage()
        .writer()
        .upsert_conversation(ConversationRow {
            id: room_id.to_owned(),
            conv_type: "GROUP".to_owned(),
            title: Some("Old Title".to_owned()),
            avatar_media_id: None,
            my_role: "MEMBER".to_owned(),
            current_epoch: 1,
            server_head_seq: local_seq,
            last_read_seq_id: local_seq,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: Some(2_000),
            updated_at_ms: 2_000,
        })
        .await
        .expect("seed conv");
    rt.storage()
        .writer()
        .upsert_sync_state(SyncStateRow {
            conversation_id: room_id.to_owned(),
            timeline_epoch: 1,
            local_last_seq: local_seq,
            gap_fill_from_seq: None,
            gap_fill_to_seq: None,
            sync_status: "IDLE".to_owned(),
            last_synced_at_ms: 2_000,
        })
        .await
        .expect("seed sync");
}

fn make_text_item(conv_id: &str, seq: u64, body: &str, ts_ms: i64) -> proto::MessageItem {
    proto::MessageItem {
        server_msg_id: format!("srv-{seq}"),
        client_msg_id: format!("cli-{seq}"),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: 1,
        seq_id: seq,
        sender_id: "u2".to_owned(),
        msg_type: proto::MessageType::Text as i32,
        body_text: body.to_owned(),
        created_at_ms: ts_ms,
        ..proto::MessageItem::default()
    }
}

async fn run_live_gap_and_events_mock_ws(listener: TcpListener) {
    let (tcp, _) = listener.accept().await.expect("accept ws");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_ws_hello_and_sync(&mut ws, "jwt-live-1").await;

    send_ws_body(
        &mut ws,
        0,
        wire_payload::Body::MessageDeliver(proto::MessageDeliver {
            message: Some(make_text_item("room-live", 5, "msg five", 5_000)),
        }),
    )
    .await;
    let dec = decode_envelope_async(recv_ws_binary(&mut ws).await)
        .await
        .expect("decode delta");
    assert!(matches!(
        dec.payload.body,
        Some(wire_payload::Body::FetchDeltaRangeRequest(ref req))
            if req.conversation_id == "room-live"
                && req.from_seq_inclusive == 3
                && req.to_seq_inclusive == 4
    ));
    send_ws_body(
        &mut ws,
        dec.correlation_id,
        wire_payload::Body::DeltaBatch(proto::DeltaBatch {
            conversation_id: "room-live".to_owned(),
            timeline_epoch: 1,
            messages: vec![
                make_text_item("room-live", 3, "gap three", 3_000),
                make_text_item("room-live", 4, "gap four", 4_000),
            ],
            next_from_seq: 5,
            has_more: false,
        }),
    )
    .await;
    push_conv_and_block_events(&mut ws).await;
}

async fn push_conv_and_block_events<S>(ws: &mut S)
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    send_ws_body(
        ws,
        0,
        wire_payload::Body::ConversationEvent(proto::ConversationEvent {
            conversation_id: "room-live".to_owned(),
            event_kind: "UPDATED".to_owned(),
            actor_user_id: "u2".to_owned(),
            target_user_id: String::new(),
            new_role: 0,
            new_title: "Updated Group Title".to_owned(),
            timeline_epoch: 1,
            seq_id: 6,
        }),
    )
    .await;
    send_ws_body(
        ws,
        0,
        wire_payload::Body::UserBlockSyncEvent(proto::UserBlockSyncEvent {
            blocked_user_id: "u-blocked-9".to_owned(),
            is_blocked: true,
            updated_at_ms: 6_500,
        }),
    )
    .await;
}

async fn run_mobile_bg_and_force_logout_mock_ws(listener: TcpListener) {
    let (tcp1, _) = listener.accept().await.expect("accept 1");
    let mut ws1 = tokio_tungstenite::accept_async(tcp1).await.expect("ws1");
    accept_ws_hello(&mut ws1, Some("jwt-bg-1")).await;
    while let Some(Ok(frame)) = ws1.next().await {
        match frame {
            WsMessage::Binary(raw) => {
                let dec = decode_envelope_async(raw).await.expect("decode");
                if matches!(
                    dec.payload.body,
                    Some(wire_payload::Body::SyncWatermarksRequest(_))
                ) {
                    send_ws_body(
                        &mut ws1,
                        dec.correlation_id,
                        wire_payload::Body::SyncWatermarksResponse(
                            proto::SyncWatermarksResponse::default(),
                        ),
                    )
                    .await;
                }
            }
            WsMessage::Close(_) => break,
            _ => {}
        }
    }

    let (tcp2, _) = listener.accept().await.expect("accept 2");
    let mut ws2 = tokio_tungstenite::accept_async(tcp2).await.expect("ws2");
    accept_ws_hello_and_sync(&mut ws2, "jwt-bg-1").await;
    send_ws_body(
        &mut ws2,
        0,
        wire_payload::Body::ForceLogout(proto::ForceLogout {
            code: proto::ErrorCode::SessionRevoked as i32,
            revoked_session_ver: 3,
            reason: "revoked by admin".to_owned(),
        }),
    )
    .await;
}

fn fast_bg_heartbeat() -> AdaptiveHeartbeatConfig {
    AdaptiveHeartbeatConfig::with_custom_durations(
        Duration::from_secs(45),
        Duration::from_secs(15),
        Duration::from_secs(5),
        Duration::from_millis(60),
    )
}

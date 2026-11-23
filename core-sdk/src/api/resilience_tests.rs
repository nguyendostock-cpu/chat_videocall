//! End-to-end unit tests for `BLK-G3-02` & `HRK-G3-02`: offline session restore (`<= 50 ms`),
//! logout/`ForceLogout` metadata cleanup, cold-start auto-refresh + WS reconnect supervisor
//! (`ExponentialBackoff` + `ServerDraining`), live `GapDetected` delta pull, live
//! `ConversationEvent`/`UserBlockSyncEvent`, and Mobile `Background` WS disconnect (`US-024`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::secrets::SecretString;
use crate::storage::{ConversationRow, SyncStateRow, UserCacheRecord};
use crate::transport::ws_client::{decode_envelope_async, encode_envelope_async};
use crate::transport::{AdaptiveHeartbeatConfig, BackoffConfig};

use super::auth::{auth_logout, auth_restore_session};
use super::dto::{
    AppLifecyclePhase, ClientPlatform, ConnectionStateDto, CoreEvent, CoreInitConfig, NetworkStatus,
};
use super::dto_chat::PageDirectionDto;
use super::error::CoreErrorCode;
use super::messages::get_messages_page;
use super::runtime::{
    CoreRuntime, META_CURRENT_USER_ID, META_DEVICE_ID, get_runtime,
    init_runtime_with_volatile_secrets, subscribe_event_bus,
};
use super::system::{
    init_core_sdk, on_app_lifecycle_changed, on_network_changed, set_mobile_secret_tokens,
    shutdown_core_sdk,
};
use super::tests::runtime_test_lock;

fn make_cfg(
    dir: &TempDir,
    platform: ClientPlatform,
    http_url: &str,
    ws_url: &str,
) -> CoreInitConfig {
    CoreInitConfig {
        db_dir_path: dir.path().join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: dir.path().join("media").to_string_lossy().into_owned(),
        server_base_url: http_url.to_owned(),
        ws_url: ws_url.to_owned(),
        platform,
        app_version: "0.1.0".to_owned(),
        device_name: "resilience-test".to_owned(),
        mobile_db_key_hex: None,
    }
}

async fn read_http_req(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0_u8; 512];
    loop {
        let n = sock.read(&mut tmp).await.expect("read");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let hdr = String::from_utf8_lossy(&buf[..pos]);
            let len = hdr
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if buf.len() >= pos + 4 + len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

async fn write_http_json(sock: &mut tokio::net::TcpStream, status: &str, body: &str) {
    let raw = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(raw.as_bytes()).await.expect("write");
}

async fn send_ws_body<S>(ws: &mut S, corr_id: u64, body: wire_payload::Body)
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let bytes = encode_envelope_async(
        corr_id,
        Utc::now().timestamp_millis(),
        proto::WirePayload { body: Some(body) },
        false,
    )
    .await
    .expect("encode");
    ws.send(WsMessage::Binary(bytes)).await.expect("send ws");
}

async fn recv_ws_binary<S>(ws: &mut S) -> bytes::Bytes
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let frame = ws.next().await.expect("ws frame").expect("ws ok");
    let maybe_bin = match frame {
        WsMessage::Binary(b) => Some(b),
        _ => None,
    };
    maybe_bin.expect("expected binary ws frame")
}

async fn accept_ws_hello_and_sync<S>(ws: &mut S, expected_token: &str)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let hello = decode_envelope_async(recv_ws_binary(ws).await)
        .await
        .expect("decode hello");
    assert!(matches!(
        hello.payload.body,
        Some(wire_payload::Body::ClientHello(ref ch)) if ch.access_token == expected_token
    ));
    send_ws_body(
        ws,
        hello.correlation_id,
        wire_payload::Body::ServerHello(proto::ServerHello {
            negotiated_version: 1,
            server_time_ms: Utc::now().timestamp_millis(),
            heartbeat_interval_secs: 45,
            max_text_bytes: 16_384,
            max_ws_frame_bytes: 262_144,
            server_ttl_days: 14,
        }),
    )
    .await;

    let sync_req = decode_envelope_async(recv_ws_binary(ws).await)
        .await
        .expect("decode sync");
    assert!(matches!(
        sync_req.payload.body,
        Some(wire_payload::Body::SyncWatermarksRequest(_))
    ));
    send_ws_body(
        ws,
        sync_req.correlation_id,
        wire_payload::Body::SyncWatermarksResponse(proto::SyncWatermarksResponse::default()),
    )
    .await;
}

async fn wait_for_event<F>(
    rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>,
    mut pred: F,
) -> CoreEvent
where
    F: FnMut(&CoreEvent) -> bool,
{
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match rx.recv().await {
                Ok(ev) if pred(&ev) => return ev,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    return CoreEvent::ConnectionStateChanged {
                        state: ConnectionStateDto::Offline,
                    };
                }
            }
        }
    })
    .await
    .expect("timed out waiting for CoreEvent")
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

async fn seed_mobile_user_and_restart(cfg: &CoreInitConfig) {
    init_core_sdk(cfg.clone()).await.expect("init ios");
    let rt = get_runtime().expect("rt");
    rt.persist_session_identity("u-offline-1", "dev-ios-1")
        .await
        .expect("persist identity");
    rt.storage()
        .writer()
        .upsert_user_cache(UserCacheRecord {
            id: "u-offline-1".to_owned(),
            username: "linh".to_owned(),
            display_name: "Linh Local".to_owned(),
            avatar_media_id: Some("av-1".to_owned()),
            is_blocked: false,
            updated_at_ms: 1_000,
        })
        .await
        .expect("seed user");
    shutdown_core_sdk().await.expect("shutdown 1");
}

#[tokio::test]
async fn auth_restore_session_offline_under_50ms_and_clears_on_logout() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let dir = TempDir::new().expect("tempdir");
    let cfg = make_cfg(
        &dir,
        ClientPlatform::Ios,
        "http://127.0.0.1:9",
        "ws://127.0.0.1:9/v1/ws",
    );
    seed_mobile_user_and_restart(&cfg).await;

    // Act
    init_core_sdk(cfg).await.expect("reinit ios");
    on_network_changed(NetworkStatus::Offline)
        .await
        .expect("offline");
    let before_hydrate = auth_restore_session().await.expect("before hydrate");
    set_mobile_secret_tokens(Some("rt-ios-valid".to_owned())).expect("hydrate");
    let start = Instant::now();
    let restored = auth_restore_session()
        .await
        .expect("after hydrate")
        .expect("session restored");
    let elapsed_ms = start.elapsed().as_millis();
    let _ = auth_logout().await;
    let meta_after = get_runtime()
        .expect("rt")
        .storage()
        .reader()
        .get_local_meta(META_CURRENT_USER_ID)
        .await
        .expect("meta");
    let after_logout = auth_restore_session().await.expect("post logout");

    // Assert
    assert!(before_hydrate.is_none());
    assert!(elapsed_ms <= 50, "offline restore took {elapsed_ms}ms");
    assert_eq!(
        (
            restored.user.id.as_str(),
            restored.user.username.as_str(),
            restored.device_id.as_str()
        ),
        ("u-offline-1", "linh", "dev-ios-1")
    );
    assert!(meta_after.is_none());
    assert!(after_logout.is_none());
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn auth_restore_session_clears_user_meta_on_desktop_volatile_restart() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let dir = TempDir::new().expect("tempdir");
    let cfg = make_cfg(
        &dir,
        ClientPlatform::Linux,
        "http://127.0.0.1:9",
        "ws://127.0.0.1:9/v1/ws",
    );
    init_runtime_with_volatile_secrets(cfg.clone())
        .await
        .expect("init 1");
    get_runtime()
        .expect("rt")
        .persist_session_identity("u-desk-1", "dev-desk-1")
        .await
        .expect("seed");
    shutdown_core_sdk().await.expect("shutdown 1");

    // Act
    init_runtime_with_volatile_secrets(cfg)
        .await
        .expect("init 2");
    let restored = auth_restore_session().await.expect("restore");
    let rt = get_runtime().expect("rt");
    let user_meta = rt
        .storage()
        .reader()
        .get_local_meta(META_CURRENT_USER_ID)
        .await
        .expect("user meta");
    let dev_meta = rt
        .storage()
        .reader()
        .get_local_meta(META_DEVICE_ID)
        .await
        .expect("dev meta");

    // Assert
    assert!(restored.is_none());
    assert!(user_meta.is_none());
    assert_eq!(dev_meta.as_deref(), Some("dev-desk-1"));
    shutdown_core_sdk().await.expect("shutdown 2");
}

async fn run_draining_mock_ws(listener: TcpListener, conns: Arc<AtomicUsize>) -> Duration {
    let (tcp1, _) = listener.accept().await.expect("accept ws 1");
    let mut ws1 = tokio_tungstenite::accept_async(tcp1).await.expect("ws1");
    conns.fetch_add(1, Ordering::Relaxed);
    accept_ws_hello_and_sync(&mut ws1, "jwt-cold-fresh").await;
    send_ws_body(
        &mut ws1,
        0,
        wire_payload::Body::ServerDraining(proto::ServerDraining {
            reconnect_jitter_min_ms: 120,
            reconnect_jitter_max_ms: 120,
            shutdown_deadline_ms: 5_000,
            reason: "rolling-restart".to_owned(),
        }),
    )
    .await;
    let drained_at = Instant::now();
    let _ = ws1.send(WsMessage::Close(None)).await;

    let (tcp2, _) = listener.accept().await.expect("accept ws 2");
    let elapsed = drained_at.elapsed();
    let mut ws2 = tokio_tungstenite::accept_async(tcp2).await.expect("ws2");
    conns.fetch_add(1, Ordering::Relaxed);
    accept_ws_hello_and_sync(&mut ws2, "jwt-cold-fresh").await;
    elapsed
}

async fn wait_for_conn_state(
    rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>,
    target: ConnectionStateDto,
) {
    let _ = wait_for_event(
        rx,
        |e| matches!(e, CoreEvent::ConnectionStateChanged { state } if *state == target),
    )
    .await;
}

async fn run_mock_refresh_http(listener: TcpListener, refresh_hits: Arc<AtomicUsize>) {
    let (mut sock, _) = listener.accept().await.expect("accept http");
    let req = read_http_req(&mut sock).await;
    assert!(req.starts_with("POST /api/v1/auth/refresh "));
    refresh_hits.fetch_add(1, Ordering::Relaxed);
    write_http_json(
        &mut sock,
        "200 OK",
        r#"{"access_token":"jwt-cold-fresh","access_expires_in_secs":900,"refresh_token":"rt-rotated"}"#,
    )
    .await;
}

#[tokio::test]
async fn ws_supervisor_auto_refreshes_and_reconnects_after_server_draining() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("http");
    let http_addr = http_listener.local_addr().expect("http addr");
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");

    let refresh_hits = Arc::new(AtomicUsize::new(0));
    let http_task = tokio::spawn(run_mock_refresh_http(
        http_listener,
        Arc::clone(&refresh_hits),
    ));
    let ws_conns = Arc::new(AtomicUsize::new(0));
    let ws_task = tokio::spawn(run_draining_mock_ws(ws_listener, Arc::clone(&ws_conns)));

    let dir = TempDir::new().expect("tempdir");
    let cfg = make_cfg(
        &dir,
        ClientPlatform::Ios,
        &format!("http://{http_addr}"),
        &format!("ws://{ws_addr}/v1/ws"),
    );
    let mut rx = subscribe_event_bus();
    init_core_sdk(cfg).await.expect("init");
    let rt = get_runtime().expect("rt");
    rt.ws_supervisor().set_backoff_override(BackoffConfig {
        initial: Duration::from_millis(20),
        max: Duration::from_millis(100),
        jitter_ratio: 0.0,
    });
    rt.persist_session_identity("u-recon", "dev-recon")
        .await
        .expect("persist");
    set_mobile_secret_tokens(Some("rt-cold-initial".to_owned())).expect("hydrate");

    // Act
    assert!(auth_restore_session().await.expect("restore").is_some());
    wait_for_conn_state(&mut rx, ConnectionStateDto::Connected).await;
    wait_for_conn_state(&mut rx, ConnectionStateDto::Draining).await;
    wait_for_conn_state(&mut rx, ConnectionStateDto::Connected).await;
    http_task.await.expect("http task");
    let reconnect_elapsed = ws_task.await.expect("ws task");

    // Assert
    assert_eq!(
        (
            refresh_hits.load(Ordering::Relaxed),
            ws_conns.load(Ordering::Relaxed)
        ),
        (1, 2)
    );
    assert!(reconnect_elapsed >= Duration::from_millis(90));
    shutdown_core_sdk().await.expect("shutdown");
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

#[tokio::test]
async fn ws_live_gap_detected_fills_delta_and_applies_conv_and_block_events() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let ws_task = tokio::spawn(run_live_gap_and_events_mock_ws(ws_listener));

    let dir = TempDir::new().expect("tempdir");
    let cfg = make_cfg(
        &dir,
        ClientPlatform::Ios,
        "http://127.0.0.1:9",
        &format!("ws://{ws_addr}/v1/ws"),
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

async fn accept_ws_hello_only<S>(ws: &mut S, expected_token: &str)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let hello = decode_envelope_async(recv_ws_binary(ws).await)
        .await
        .expect("decode hello");
    assert!(matches!(
        hello.payload.body,
        Some(wire_payload::Body::ClientHello(ref ch)) if ch.access_token == expected_token
    ));
    send_ws_body(
        ws,
        hello.correlation_id,
        wire_payload::Body::ServerHello(proto::ServerHello {
            negotiated_version: 1,
            server_time_ms: Utc::now().timestamp_millis(),
            heartbeat_interval_secs: 45,
            max_text_bytes: 16_384,
            max_ws_frame_bytes: 262_144,
            server_ttl_days: 14,
        }),
    )
    .await;
}

async fn run_mobile_bg_and_force_logout_mock_ws(listener: TcpListener) {
    let (tcp1, _) = listener.accept().await.expect("accept 1");
    let mut ws1 = tokio_tungstenite::accept_async(tcp1).await.expect("ws1");
    accept_ws_hello_only(&mut ws1, "jwt-bg-1").await;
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

#[tokio::test]
async fn ws_force_logout_clears_local_meta_and_mobile_background_closes_ws() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let ws_task = tokio::spawn(run_mobile_bg_and_force_logout_mock_ws(ws_listener));
    let dir = TempDir::new().expect("tempdir");
    let cfg = make_cfg(
        &dir,
        ClientPlatform::Android,
        "http://127.0.0.1:9",
        &format!("ws://{ws_addr}/v1/ws"),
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

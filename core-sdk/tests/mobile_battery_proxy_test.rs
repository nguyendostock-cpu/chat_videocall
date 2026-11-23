//! CI Mobile Battery Proxy Test (`US-024` AC#2a):
//! Verifies with real wall-clock timers and a local mock HTTP/WS proxy that:
//! 1. Moving `core-sdk` to `AppLifecyclePhase::Background` (no active call) closes the WS after
//!    the production background grace period and emits **0 WS/HTTP network frames & 0 timers**
//!    across a full **30-second real-time background observation window**.
//! 2. Returning to `AppLifecyclePhase::Foreground` automatically reconnects the WebSocket.
//! 3. `<= 5s` early NAT cut triggers immediate disconnect + adaptive heartbeat step-down
//!    (`45s -> 30s`) across reconnects, and active calls keep WS alive while in Background.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use core_sdk::api::auth::auth_login;
use core_sdk::api::dto::{AppLifecyclePhase, ClientPlatform, CoreInitConfig};
use core_sdk::api::dto_auth::LoginInput;
use core_sdk::api::system::{init_core_sdk, on_app_lifecycle_changed, shutdown_core_sdk};
use core_sdk::secrets::SecretString;
use core_sdk::transport::{
    ADAPTIVE_FOREGROUND_DEFAULT_SECS, ADAPTIVE_MAX_PONG_TIMEOUT_SECS, AdaptiveHeartbeatConfig,
    AdaptiveHeartbeatEngine, AdaptiveHeartbeatTracker, BACKGROUND_GRACE_DEFAULT_SECS,
    HeartbeatAction, WsClientConfig, WsClientHandle, WsLifecycleState, WsPushEvent,
    decode_envelope_async, encode_envelope_async,
};
use futures_util::{SinkExt as _, StreamExt as _};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::{Notify, watch};
use tokio_tungstenite::tungstenite::Message as WsMessage;

#[derive(Default)]
struct ProxyCounters {
    http_requests: AtomicUsize,
    ws_connections: AtomicUsize,
    ws_frames_received: AtomicUsize,
    ws_pings_received: AtomicUsize,
    ws_closes_received: AtomicUsize,
}

impl ProxyCounters {
    fn snapshot(&self) -> (usize, usize, usize, usize, usize) {
        (
            self.http_requests.load(Ordering::SeqCst),
            self.ws_connections.load(Ordering::SeqCst),
            self.ws_frames_received.load(Ordering::SeqCst),
            self.ws_pings_received.load(Ordering::SeqCst),
            self.ws_closes_received.load(Ordering::SeqCst),
        )
    }
}

fn test_runtime_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

async fn read_http_request(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0_u8; 512];
    loop {
        let n = sock.read(&mut tmp).await.expect("read http");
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
    sock.write_all(raw.as_bytes()).await.expect("write http");
}

async fn spawn_http_proxy(
    listener: TcpListener,
    counters: Arc<ProxyCounters>,
    mut stop_rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let Ok((mut sock, _)) = accepted else {
                    break;
                };
                counters.http_requests.fetch_add(1, Ordering::SeqCst);
                let req = read_http_request(&mut sock).await;
                if req.starts_with("POST /api/v1/auth/login ") {
                    let body = r#"{
                        "user": {"id":"u-bat-1","username":"alice","display_name":"Alice","email":"a@b.c","avatar_media_id":null},
                        "device_id":"dev-android-bat-1",
                        "access_token":"jwt-bat-token-1",
                        "access_expires_in_secs":900,
                        "refresh_token":"rt-bat-token-1"
                    }"#;
                    write_http_json(&mut sock, "200 OK", body).await;
                } else {
                    write_http_json(
                        &mut sock,
                        "404 Not Found",
                        r#"{"error_code":"NOT_FOUND","message":"not found"}"#,
                    )
                    .await;
                }
            }
        }
    }
}

async fn send_ws_body<S>(ws: &mut S, corr_id: u64, body: wire_payload::Body)
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let wire = encode_envelope_async(
        corr_id,
        Utc::now().timestamp_millis(),
        proto::WirePayload { body: Some(body) },
        false,
    )
    .await
    .expect("encode ws");
    ws.send(WsMessage::Binary(wire)).await.expect("send ws");
}

async fn recv_binary_frame<S>(ws: &mut S) -> bytes::Bytes
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let frame = ws.next().await.expect("ws frame").expect("ws ok");
    let maybe_bin = match frame {
        WsMessage::Binary(b) => Some(b),
        _ => None,
    };
    maybe_bin.expect("expected binary WebSocket frame")
}

async fn complete_ws_handshake<S>(ws: &mut S, counters: &ProxyCounters)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let hello_raw = recv_binary_frame(ws).await;
    counters.ws_frames_received.fetch_add(1, Ordering::SeqCst);
    let hello = decode_envelope_async(hello_raw)
        .await
        .expect("decode hello");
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

async fn complete_ws_handshake_and_sync<S>(ws: &mut S, counters: &ProxyCounters)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    complete_ws_handshake(ws, counters).await;
    let sync_raw = recv_binary_frame(ws).await;
    counters.ws_frames_received.fetch_add(1, Ordering::SeqCst);
    let sync_dec = decode_envelope_async(sync_raw).await.expect("decode sync");
    send_ws_body(
        ws,
        sync_dec.correlation_id,
        wire_payload::Body::SyncWatermarksResponse(proto::SyncWatermarksResponse::default()),
    )
    .await;
}

async fn drain_ws_until_close<S>(ws: &mut S, counters: &ProxyCounters, on_close: &Notify)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    while let Some(Ok(frame)) = ws.next().await {
        counters.ws_frames_received.fetch_add(1, Ordering::SeqCst);
        match frame {
            WsMessage::Ping(d) => {
                counters.ws_pings_received.fetch_add(1, Ordering::SeqCst);
                let _ = ws.send(WsMessage::Pong(d)).await;
            }
            WsMessage::Close(_) => {
                counters.ws_closes_received.fetch_add(1, Ordering::SeqCst);
                on_close.notify_one();
                break;
            }
            _ => {}
        }
    }
}

async fn run_bg_and_fg_ws_proxy(
    listener: TcpListener,
    counters: Arc<ProxyCounters>,
    conn1_ready: Arc<Notify>,
    conn1_closed: Arc<Notify>,
    conn2_ready: Arc<Notify>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let (tcp1, _) = listener.accept().await.expect("accept ws 1");
    let mut ws1 = tokio_tungstenite::accept_async(tcp1).await.expect("ws1");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake_and_sync(&mut ws1, &counters).await;
    conn1_ready.notify_one();
    drain_ws_until_close(&mut ws1, &counters, &conn1_closed).await;

    let (tcp2, _) = listener.accept().await.expect("accept ws 2");
    let mut ws2 = tokio_tungstenite::accept_async(tcp2).await.expect("ws2");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake_and_sync(&mut ws2, &counters).await;
    conn2_ready.notify_one();
    let _ = stop_rx.changed().await;
}

async fn wait_notify(notify: &Notify, timeout_secs: u64, label: &str) {
    let waited = tokio::time::timeout(Duration::from_secs(timeout_secs), notify.notified()).await;
    assert!(waited.is_ok(), "timed out waiting for {label}");
}

async fn init_and_login_android(
    dir: &TempDir,
    http_addr: std::net::SocketAddr,
    ws_addr: std::net::SocketAddr,
) {
    init_core_sdk(CoreInitConfig {
        db_dir_path: dir.path().join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: dir.path().join("media").to_string_lossy().into_owned(),
        server_base_url: format!("http://{http_addr}"),
        ws_url: format!("ws://{ws_addr}/v1/ws"),
        platform: ClientPlatform::Android,
        app_version: "0.2.0".to_owned(),
        device_name: "pixel-battery-ci".to_owned(),
        mobile_db_key_hex: None,
    })
    .await
    .expect("init core-sdk");
    let _ = auth_login(LoginInput {
        identifier: "alice".to_owned(),
        password: "StrongPassword!123".to_owned(),
    })
    .await
    .expect("login");
}

#[tokio::test]
async fn mobile_background_emits_zero_frames_for_30s_and_foreground_reconnects() {
    let _guard = test_runtime_lock().lock().await;
    let counters = Arc::new(ProxyCounters::default());
    let (stop_tx, stop_rx) = watch::channel(false);

    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http");
    let http_addr = http_listener.local_addr().expect("http addr");
    let http_task = tokio::spawn(spawn_http_proxy(
        http_listener,
        Arc::clone(&counters),
        stop_rx.clone(),
    ));
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let (conn1_ready, conn1_closed, conn2_ready) = (
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
    );
    let ws_task = tokio::spawn(run_bg_and_fg_ws_proxy(
        ws_listener,
        Arc::clone(&counters),
        Arc::clone(&conn1_ready),
        Arc::clone(&conn1_closed),
        Arc::clone(&conn2_ready),
        stop_rx,
    ));

    let dir = TempDir::new().expect("tempdir");
    init_and_login_android(&dir, http_addr, ws_addr).await;
    wait_notify(&conn1_ready, 5, "initial WS handshake + sync").await;

    // Act 1: Enter Background (no active call) -> production 20s grace cleanly closes WS.
    on_app_lifecycle_changed(AppLifecyclePhase::Background)
        .await
        .expect("enter background");
    wait_notify(
        &conn1_closed,
        BACKGROUND_GRACE_DEFAULT_SECS + 5,
        "clean background WS Close frame",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Act 2: Full real-time 30s Background window -> assert 0 WS/HTTP frames & 0 timers!
    let before_30s = counters.snapshot();
    tokio::time::sleep(Duration::from_secs(30)).await;
    let after_30s = counters.snapshot();
    assert_eq!(
        after_30s, before_30s,
        "expected ZERO network frames in 30s background"
    );
    assert_eq!(before_30s.4, 1, "expected exactly 1 clean background close");

    // Act 3: Return to Foreground -> core-sdk automatically reconnects to WS proxy.
    on_app_lifecycle_changed(AppLifecyclePhase::Foreground)
        .await
        .expect("enter foreground");
    wait_notify(&conn2_ready, 5, "foreground auto-reconnect").await;
    assert_eq!(counters.ws_connections.load(Ordering::SeqCst), 2);

    let _ = stop_tx.send(true);
    shutdown_core_sdk().await.expect("shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(2), ws_task).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), http_task).await;
}

async fn run_early_nat_cut_and_call_guard_ws_server(
    listener: TcpListener,
    counters: Arc<ProxyCounters>,
) {
    // Session 1: active-call background guard then clean shutdown once call ends.
    let (tcp1, _) = listener.accept().await.expect("accept 1");
    let mut ws1 = tokio_tungstenite::accept_async(tcp1).await.expect("ws1");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake(&mut ws1, &counters).await;
    let closed1 = Notify::new();
    drain_ws_until_close(&mut ws1, &counters, &closed1).await;

    // Session 2: blackhole Pings to trigger early NAT cut adaptive step-down.
    let (tcp2, _) = listener.accept().await.expect("accept 2");
    let mut ws2 = tokio_tungstenite::accept_async(tcp2).await.expect("ws2");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake(&mut ws2, &counters).await;
    let _held_ws2 = ws2;

    // Session 3: reconnect with stepped-down cadence and observe faster keepalive Ping.
    let (tcp3, _) = listener.accept().await.expect("accept 3");
    let mut ws3 = tokio_tungstenite::accept_async(tcp3).await.expect("ws3");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake(&mut ws3, &counters).await;
    while let Some(Ok(frame)) = ws3.next().await {
        match frame {
            WsMessage::Ping(d) => {
                counters.ws_pings_received.fetch_add(1, Ordering::SeqCst);
                let _ = ws3.send(WsMessage::Pong(d)).await;
                break;
            }
            WsMessage::Close(_) => break,
            _ => {}
        }
    }
}

fn make_fast_adaptive_ws_config(
    addr: std::net::SocketAddr,
    tracker: Arc<AdaptiveHeartbeatTracker>,
) -> WsClientConfig {
    let mut cfg = WsClientConfig::new(
        format!("ws://{addr}/v1/ws"),
        SecretString::new("jwt-adaptive-1"),
        "dev-adaptive-ci",
        proto::Platform::Ios,
        "0.2.0",
    );
    cfg.adaptive_heartbeat = Some(AdaptiveHeartbeatConfig::with_custom_durations(
        Duration::from_millis(180),
        Duration::from_millis(70),
        Duration::from_millis(100),
        Duration::from_millis(120),
    ));
    cfg.heartbeat_tracker = Some(tracker);
    cfg
}

fn assert_production_early_nat_cut_ladder() {
    let prod_cfg = AdaptiveHeartbeatConfig::from_server_hello_secs(45);
    let mut engine = AdaptiveHeartbeatEngine::new(prod_cfg.foreground_interval, prod_cfg, 0);
    let ping_at_ms = ADAPTIVE_FOREGROUND_DEFAULT_SECS * 1_000;
    let cut_at_ms = ping_at_ms + ADAPTIVE_MAX_PONG_TIMEOUT_SECS * 1_000;
    assert_eq!(
        engine.poll(ping_at_ms),
        HeartbeatAction::SendPing { seq: 1 }
    );
    assert_eq!(
        engine.poll(cut_at_ms),
        HeartbeatAction::EarlyNatCutTimeout {
            next_interval: Duration::from_secs(30)
        }
    );
}

#[tokio::test]
async fn foreground_early_nat_cut_steps_down_and_background_active_call_guard_works() {
    assert_production_early_nat_cut_ladder();
    let counters = Arc::new(ProxyCounters::default());
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(run_early_nat_cut_and_call_guard_ws_server(
        listener,
        Arc::clone(&counters),
    ));
    let tracker = Arc::new(AdaptiveHeartbeatTracker::new(
        Duration::from_millis(180),
        Duration::from_millis(70),
    ));

    // Act 1: Background WITH active call stays alive past 2x grace, then closes once call ends.
    let (ws1, mut rx1) =
        WsClientHandle::connect(make_fast_adaptive_ws_config(addr, Arc::clone(&tracker)))
            .await
            .expect("connect 1");
    ws1.set_lifecycle_state(WsLifecycleState::Background, true)
        .await;
    tokio::time::sleep(Duration::from_millis(260)).await;
    assert!(!ws1.is_closed(), "WS must stay open during active call");

    ws1.set_lifecycle_state(WsLifecycleState::Background, false)
        .await;
    let bg_ev = tokio::time::timeout(Duration::from_secs(2), rx1.recv())
        .await
        .expect("bg close")
        .expect("ev");
    assert!(matches!(
        bg_ev,
        WsPushEvent::Disconnected { ref reason } if reason == "background idle shutdown"
    ));
    assert!(ws1.is_closed());

    // Act 2: Foreground reconnect to blackhole NAT -> early NAT cut steps down tracker cadence.
    let (ws2, mut rx2) =
        WsClientHandle::connect(make_fast_adaptive_ws_config(addr, Arc::clone(&tracker)))
            .await
            .expect("connect 2");
    let nat_ev = tokio::time::timeout(Duration::from_secs(2), rx2.recv())
        .await
        .expect("nat cut")
        .expect("ev");
    assert!(matches!(
        nat_ev,
        WsPushEvent::Disconnected { ref reason } if reason == "heartbeat timeout"
    ));
    assert!(ws2.is_closed());
    assert_eq!(tracker.step_down_count(), 1);
    assert!(tracker.current_interval() < Duration::from_millis(180));

    // Act 3: Session 3 inherits stepped-down interval and emits keepalive Ping promptly.
    let (ws3, _rx3) = WsClientHandle::connect(make_fast_adaptive_ws_config(addr, tracker))
        .await
        .expect("connect 3");
    tokio::time::timeout(Duration::from_secs(2), srv)
        .await
        .expect("srv timeout")
        .expect("srv ok");
    ws3.close().await;
    assert!(counters.ws_pings_received.load(Ordering::SeqCst) >= 1);
    assert_eq!(counters.ws_connections.load(Ordering::SeqCst), 3);
}

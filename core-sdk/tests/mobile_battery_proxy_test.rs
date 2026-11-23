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

mod mobile_battery_proxy;

use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::{Notify, watch};

use chat_proto::v1 as proto;

use core_sdk::api::auth::auth_login;
use core_sdk::api::dto::{AppLifecyclePhase, ClientPlatform, CoreInitConfig};
use core_sdk::api::dto_auth::LoginInput;
use core_sdk::api::system::{init_core_sdk, on_app_lifecycle_changed, shutdown_core_sdk};
use core_sdk::secrets::SecretString;
use core_sdk::transport::{
    ADAPTIVE_FOREGROUND_DEFAULT_SECS, ADAPTIVE_MAX_PONG_TIMEOUT_SECS, AdaptiveHeartbeatConfig,
    AdaptiveHeartbeatEngine, AdaptiveHeartbeatTracker, BACKGROUND_GRACE_DEFAULT_SECS,
    HeartbeatAction, WsClientConfig, WsClientHandle, WsLifecycleState, WsPushEvent,
};

use mobile_battery_proxy::{
    ProxyCounters, run_bg_and_fg_ws_proxy, run_early_nat_cut_and_call_guard_ws_server,
    spawn_http_proxy,
};

#[tokio::test]
async fn mobile_background_emits_zero_frames_for_30s_and_foreground_reconnects() {
    // Arrange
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

    // Assert
    assert_eq!(counters.ws_connections.load(Ordering::SeqCst), 2);
    let _ = stop_tx.send(true);
    shutdown_core_sdk().await.expect("shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(2), ws_task).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), http_task).await;
}

#[tokio::test]
async fn foreground_early_nat_cut_steps_down_and_background_active_call_guard_works() {
    // Arrange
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

    // Assert
    assert!(counters.ws_pings_received.load(Ordering::SeqCst) >= 1);
    assert_eq!(counters.ws_connections.load(Ordering::SeqCst), 3);
}

fn test_runtime_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

async fn wait_notify(notify: &Notify, timeout_secs: u64, label: &str) {
    let waited = tokio::time::timeout(Duration::from_secs(timeout_secs), notify.notified()).await;
    assert!(waited.is_ok(), "timed out waiting for {label}");
}

async fn init_and_login_android(dir: &TempDir, http_addr: SocketAddr, ws_addr: SocketAddr) {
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

fn make_fast_adaptive_ws_config(
    addr: SocketAddr,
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

//! Offline session restore (`<= 50 ms`), volatile desktop cleanup, and `ServerDraining` reconnect tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures_util::SinkExt as _;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::storage::UserCacheRecord;
use crate::transport::BackoffConfig;

use super::super::auth::{auth_logout, auth_restore_session};
use super::super::dto::{ClientPlatform, ConnectionStateDto, CoreInitConfig, NetworkStatus};
use super::super::runtime::{
    META_CURRENT_USER_ID, META_DEVICE_ID, get_runtime, init_runtime_with_volatile_secrets,
    subscribe_event_bus,
};
use super::super::system::{
    init_core_sdk, on_network_changed, set_mobile_secret_tokens, shutdown_core_sdk,
};
use super::super::tests::mock_wire::{
    accept_ws_hello_and_sync, make_live_cfg, read_http_req, send_ws_body, wait_for_conn_state,
    write_http_json,
};
use super::super::tests::runtime_test_lock;

#[tokio::test]
async fn auth_restore_session_offline_under_50ms_and_clears_on_logout() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let dir = TempDir::new().expect("tempdir");
    let cfg = make_live_cfg(
        &dir,
        ClientPlatform::Ios,
        "http://127.0.0.1:9",
        "ws://127.0.0.1:9/v1/ws",
        "0.1.0",
        "resilience-test",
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
    let cfg = make_live_cfg(
        &dir,
        ClientPlatform::Linux,
        "http://127.0.0.1:9",
        "ws://127.0.0.1:9/v1/ws",
        "0.1.0",
        "resilience-test",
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
    let cfg = make_live_cfg(
        &dir,
        ClientPlatform::Ios,
        &format!("http://{http_addr}"),
        &format!("ws://{ws_addr}/v1/ws"),
        "0.1.0",
        "resilience-test",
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

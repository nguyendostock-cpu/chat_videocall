//! Wave 4C.1A API-layer regression tests (`HRK-G3-P4-01`, `HRK-G3-P4-02`, `MED-G3-P4-02`,
//! and `BLK-G3-P4-01` persisted device keys).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tempfile::tempdir;
use tokio::net::TcpListener;

use crate::secrets::SecretString;

use super::super::calls::{call_join_group_sfu, get_ice_servers};
use super::super::dto::{ClientPlatform, CoreEvent};
use super::super::phase4_disk_probe::{
    DiskSpaceProbe, parse_unix_df_avail_bytes, parse_windows_fsutil_avail_bytes,
};
use super::super::phase4_e2ee::e2ee_initialize_device_keys;
use super::super::phase4_storage::{get_storage_health, verify_local_db_integrity};
use super::super::phase4_telemetry::{
    get_telemetry_status, get_transport_diagnostics, set_preferred_media_region,
    set_telemetry_opt_in,
};
use super::super::runtime::{get_runtime, shutdown_runtime, subscribe_event_bus};
use super::super::system::init_core_sdk;
use super::super::tests::mock_wire::{
    accept_ws_hello, make_live_cfg, read_http_req, recv_ws_envelope, wait_for_event,
    write_http_json,
};
use super::super::tests::runtime_test_lock;
use super::setup_test_runtime;

#[test]
fn disk_probe_parsers_extract_free_bytes_for_windows_and_unix_zero_unsafe() {
    let win_out = "\
Total free bytes                :  27,962,400,768 ( 26.0 GB)\n\
Total bytes                     : 255,004,241,920 (237.5 GB)\n\
Total quota free bytes          :  12,345,678,900 ( 11.5 GB)\n";
    assert_eq!(
        parse_windows_fsutil_avail_bytes(win_out),
        Some(12_345_678_900)
    );

    let unix_out = "\
Filesystem 1024-blocks Used Available Capacity Mounted on\n\
/dev/sda1 104857600 52428800 52428800 50% /\n";
    assert_eq!(parse_unix_df_avail_bytes(unix_out), Some(52_428_800 * 1024));

    let dir = tempdir().expect("tempdir");
    let probe = DiskSpaceProbe::new();
    let free = probe.probe_available_bytes(dir.path(), 0);
    assert!(free > 0, "live OS disk probe must report > 0 free bytes");
}

#[tokio::test]
async fn transport_connector_ws_sets_honest_wss_only_and_region_routes_ice_and_sfu() {
    let _lock = runtime_test_lock().lock().await;
    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http");
    let http_addr = http_listener.local_addr().expect("http addr");
    let ice_region_hits = Arc::new(AtomicUsize::new(0));
    let sfu_region_hits = Arc::new(AtomicUsize::new(0));
    let http_srv = tokio::spawn(serve_region_http(
        http_listener,
        Arc::clone(&ice_region_hits),
        Arc::clone(&sfu_region_hits),
    ));

    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let ws_srv = tokio::spawn(serve_single_ws_hello(ws_listener));

    let dir = tempdir().expect("tempdir");
    let mut rx = subscribe_event_bus();
    init_core_sdk(make_live_cfg(
        &dir,
        ClientPlatform::Android,
        &format!("http://{http_addr}"),
        &format!("ws://{ws_addr}/v1/ws"),
        "0.4.0",
        "wave4c-test",
    ))
    .await
    .expect("init");
    let rt = get_runtime().expect("rt");
    rt.persist_session_identity("u-reg-1", "dev-reg-1")
        .await
        .expect("persist");
    rt.http().set_session_credentials(
        Some(SecretString::new("jwt-reg-1")),
        Some("dev-reg-1".to_owned()),
    );

    let before_diag = get_transport_diagnostics().await.expect("before diag");
    assert_eq!(before_diag.active_transport, "WSS_ONLY");
    assert!(!before_diag.is_udp_blocked);

    rt.spawn_connect_ws_if_ready();
    let _ = wait_for_event(
        &mut rx,
        |e| matches!(e, CoreEvent::ConnectionStateChanged { state } if *state == super::super::dto::ConnectionStateDto::Connected),
    )
    .await;

    let after_diag = get_transport_diagnostics().await.expect("after diag");
    assert_eq!(after_diag.active_transport, "WSS_ONLY");
    assert_eq!(after_diag.quic_fallback_ms, None);

    assert_region_routing_for_ice_and_sfu(&ice_region_hits, &sfu_region_hits).await;

    http_srv.await.expect("http");
    ws_srv.await.expect("ws");
    shutdown_runtime().await.expect("shutdown");
}

async fn serve_single_ws_hello(ws_listener: TcpListener) {
    let (stream, _) = ws_listener.accept().await.expect("ws accept");
    let mut ws = tokio_tungstenite::accept_async(stream)
        .await
        .expect("ws upgrade");
    accept_ws_hello(&mut ws, Some("jwt-reg-1")).await;
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        recv_ws_envelope(&mut ws),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
}

async fn assert_region_routing_for_ice_and_sfu(
    ice_region_hits: &AtomicUsize,
    sfu_region_hits: &AtomicUsize,
) {
    let _ = get_ice_servers().await.expect("ice auto");
    let region_status = set_preferred_media_region(Some("eu-west".to_owned()))
        .await
        .expect("set region");
    assert_eq!(region_status.active_region, "eu-west");
    let _ = get_ice_servers().await.expect("ice eu-west");
    assert_eq!(ice_region_hits.load(Ordering::SeqCst), 1);

    let join = call_join_group_sfu("conv-reg".to_owned(), true)
        .await
        .expect("join sfu");
    assert_eq!(join.room_id, "sfu-conv-reg");
    assert!(join.sframe_required);
    assert_eq!(sfu_region_hits.load(Ordering::SeqCst), 1);

    let post_region_diag = get_transport_diagnostics().await.expect("post region diag");
    assert_eq!(post_region_diag.active_media_region, "eu-west");
}

#[tokio::test]
async fn telemetry_records_sqlite_health_and_persisted_e2ee_uses_real_device_id() {
    let _lock = runtime_test_lock().lock().await;
    let dir = tempdir().expect("tempdir");
    setup_test_runtime(dir.path()).await;

    let rt = get_runtime().expect("rt");
    rt.persist_session_identity("u-tele-1", "dev-real-99")
        .await
        .expect("persist");
    rt.http()
        .set_session_credentials(None, Some("dev-real-99".to_owned()));

    let keys = e2ee_initialize_device_keys(10).expect("init keys");
    assert_eq!(keys.device_id, "dev-real-99");
    let saved = rt
        .read_secret("e2ee_device_keys:u-tele-1:dev-real-99")
        .expect("secret read");
    assert!(saved.is_some(), "device keys must persist in SecretStore");

    let health = get_storage_health().await.expect("storage health");
    assert!(health.available_bytes > 0);

    set_telemetry_opt_in(true).await.expect("opt-in");
    rt.phase4().telemetry().set_sample_rate_bps(10_000);
    assert!(verify_local_db_integrity().await.expect("integrity"));
    let status = get_telemetry_status().await.expect("telemetry status");
    assert!(status.queued_events >= 1);

    shutdown_runtime().await.expect("shutdown");
}

async fn serve_region_http(
    listener: TcpListener,
    ice_region_hits: Arc<AtomicUsize>,
    sfu_region_hits: Arc<AtomicUsize>,
) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let Ok(Ok((mut sock, _))) = tokio::time::timeout_at(deadline, listener.accept()).await
        else {
            break;
        };
        let req = read_http_req(&mut sock).await;
        if req.starts_with("GET /api/v1/calls/regions") {
            write_http_json(
                &mut sock,
                "200 OK",
                r#"{"regions":[{"region_code":"eu-west","display_name":"Frankfurt","sfu_signaling_endpoint":"wss://eu.sfu.local","health_status":"HEALTHY"}]}"#,
            )
            .await;
        } else if req.starts_with("GET /api/v1/calls/ice-servers?region=eu-west") {
            ice_region_hits.fetch_add(1, Ordering::SeqCst);
            write_http_json(
                &mut sock,
                "200 OK",
                r#"{"ttl_secs":3600,"selected_region":"eu-west","failover_applied":false,"ice_servers":[{"urls":["stun:eu.turn.local:3478"]}]}"#,
            )
            .await;
        } else if req.starts_with("GET /api/v1/calls/ice-servers") {
            write_http_json(
                &mut sock,
                "200 OK",
                r#"{"ttl_secs":3600,"selected_region":"ap-southeast","failover_applied":false,"ice_servers":[{"urls":["stun:ap.turn.local:3478"]}]}"#,
            )
            .await;
        } else if req.starts_with("POST /api/v1/calls/conv-reg/sfu-token?region=eu-west") {
            sfu_region_hits.fetch_add(1, Ordering::SeqCst);
            write_http_json(
                &mut sock,
                "200 OK",
                r#"{"room_id":"sfu-conv-reg","sfu_endpoint":"wss://eu.sfu.local","call_join_token":"tok-eu","expires_in_secs":300,"region":"eu-west","failover_applied":false,"sframe_required":true}"#,
            )
            .await;
            break;
        } else if req.starts_with("PUT /api/v1/e2ee/keys/prekey-bundle") {
            write_http_json(
                &mut sock,
                "200 OK",
                r#"{"device_id":"dev-reg-1","identity_key_version":1,"signed_prekey_id":1,"available_one_time_prekeys":20,"updated_at":"2026-11-24T00:00:00Z"}"#,
            )
            .await;
        } else {
            write_http_json(&mut sock, "404 Not Found", "{}").await;
        }
    }
}

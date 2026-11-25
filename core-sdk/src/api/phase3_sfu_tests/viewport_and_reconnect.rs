//! Viewport `250 ms` debounce, real-UUID `CONSUME`, `source_kind: "screen_share"`,
//! background video pause, `ReconnectMedia` (`call_join_token`), and `PEER_KICKED` tests.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::broadcast::Receiver;

use super::super::calls::{call_join_group_sfu, sfu_send_control, sfu_update_viewport};
use super::super::dto::{AppLifecyclePhase, CoreEvent};
use super::super::error::CoreErrorCode;
use super::super::runtime::{CoreRuntime, subscribe_event_bus};
use super::super::system::{on_app_lifecycle_changed, shutdown_core_sdk};
use super::super::tests::mock_wire::{read_http_req, wait_for_event, write_http_json};
use super::super::tests::runtime_test_lock;
use super::init_authed_and_connect_ws;
use super::viewport_mock_ws::{SCR_PID, VID1_PID, VID2_PID, VpTestCounters, run_vp_ws_server};

#[tokio::test]
async fn sfu_viewport_250ms_debounce_real_uuid_consume_screenshare_reconnect_and_kick_work() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http");
    let http_addr = http_listener.local_addr().expect("http addr");
    let http_srv = tokio::spawn(serve_viewport_token_http(http_listener));

    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let counters = Arc::new(VpTestCounters::default());
    let ws_srv = tokio::spawn(run_vp_ws_server(ws_listener, Arc::clone(&counters)));

    let dir = TempDir::new().expect("tempdir");
    let mut rx = subscribe_event_bus();
    let rt = init_authed_and_connect_ws(
        &dir,
        &format!("http://{http_addr}"),
        &format!("ws://{ws_addr}/v1/ws"),
        "u-sfu-3",
        &mut rx,
    )
    .await;

    // Act & Assert
    let _ = call_join_group_sfu("conv-vp".to_owned(), true)
        .await
        .expect("join");
    let join_res = sfu_send_control("sfu-conv-vp".to_owned(), "JOIN".to_owned(), "{}".to_owned())
        .await
        .expect("join ctrl");
    assert!(join_res.contains(SCR_PID));
    let _ = wait_for_event(
        &mut rx,
        |e| matches!(e, CoreEvent::SfuEventReceived { event_type, json_payload, .. } if event_type == "NEW_PRODUCER" && json_payload.contains(VID2_PID)),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(counters.recv_transport_count.load(Ordering::SeqCst), 1);
    assert!(counters.consume_count.load(Ordering::SeqCst) >= 4);

    // Non-UUID consumer_id must be skipped safely without hitting WS.
    let skipped = sfu_send_control(
        "sfu-conv-vp".to_owned(),
        "PAUSE_CONSUMER".to_owned(),
        r#"{"consumer_id":"vc-not-a-uuid"}"#.to_owned(),
    )
    .await
    .expect("non-UUID skipped safely");
    assert!(skipped.contains("skipped"));

    exercise_vp_debounce_and_minimize(&rt, &counters).await;
    exercise_vp_reconnect_and_kick(&rt, &mut rx, &counters).await;

    http_srv.await.expect("http");
    ws_srv.await.expect("ws");
    shutdown_core_sdk().await.expect("shutdown");
}

async fn exercise_vp_debounce_and_minimize(rt: &CoreRuntime, counters: &VpTestCounters) {
    sfu_update_viewport(
        "sfu-conv-vp".to_owned(),
        vec![
            SCR_PID.to_owned(),
            VID1_PID.to_owned(),
            VID2_PID.to_owned(),
            "unconsumed-fake-pid".to_owned(),
        ],
        false,
    )
    .await
    .expect("vp 1");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(counters.pause_count.load(Ordering::SeqCst), 0);

    sfu_update_viewport(
        "sfu-conv-vp".to_owned(),
        vec![SCR_PID.to_owned(), VID1_PID.to_owned()],
        false,
    )
    .await
    .expect("vp 2");
    tokio::time::sleep(Duration::from_millis(340)).await;
    assert_eq!(counters.pause_count.load(Ordering::SeqCst), 1);
    assert!(counters.screen_high_layer_seen.load(Ordering::SeqCst));

    on_app_lifecycle_changed(AppLifecyclePhase::Background)
        .await
        .expect("minimize");
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(counters.pause_count.load(Ordering::SeqCst) >= 3);
    assert!(rt.call_state().has_active_call());

    on_app_lifecycle_changed(AppLifecyclePhase::Foreground)
        .await
        .expect("foreground");
}

async fn exercise_vp_reconnect_and_kick(
    rt: &CoreRuntime,
    rx: &mut Receiver<CoreEvent>,
    counters: &VpTestCounters,
) {
    let _ = wait_for_event(
        rx,
        |e| matches!(e, CoreEvent::SfuEventReceived { event_type, .. } if event_type == "RECONNECT_MEDIA"),
    )
    .await;
    let _ = wait_for_event(
        rx,
        |e| matches!(e, CoreEvent::SfuEventReceived { event_type, json_payload, .. } if event_type == "MEDIA_READY" && json_payload.contains("reconnect")),
    )
    .await;
    let kicked_ev = wait_for_event(
        rx,
        |e| matches!(e, CoreEvent::SfuEventReceived { event_type, peer_user_id, .. } if event_type == "PEER_KICKED" && peer_user_id == "u-sfu-3"),
    )
    .await;
    assert!(matches!(kicked_ev, CoreEvent::SfuEventReceived { .. }));
    assert_eq!(counters.reconnect_count.load(Ordering::SeqCst), 1);
    assert!(counters.recv_transport_count.load(Ordering::SeqCst) >= 2);
    assert!(!rt.call_state().has_active_call());

    let blocked = sfu_send_control(
        "sfu-conv-vp".to_owned(),
        "RESUME_CONSUMER".to_owned(),
        "{}".to_owned(),
    )
    .await
    .expect_err("kicked user cannot control room");
    assert_eq!(blocked.code, CoreErrorCode::Forbidden);
}

async fn serve_viewport_token_http(listener: TcpListener) {
    loop {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let req = read_http_req(&mut sock).await;
        if req.starts_with("GET /api/v1/calls/active ") {
            write_http_json(
                &mut sock,
                "200 OK",
                r#"{"server_time_ms":0,"active_p2p_call":null,"active_sfu_rooms":[]}"#,
            )
            .await;
            continue;
        }
        write_http_json(
            &mut sock,
            "200 OK",
            r#"{"room_id":"sfu-conv-vp","sfu_endpoint":"wss://sfu.vp","call_join_token":"vp-jwt","expires_in_secs":300}"#,
        )
        .await;
        break;
    }
}

//! Viewport `250 ms` debounce, background video pause, `ReconnectMedia`, and `PEER_KICKED` tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::broadcast::Receiver;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use super::super::calls::{call_join_group_sfu, sfu_send_control, sfu_update_viewport};
use super::super::dto::{AppLifecyclePhase, CoreEvent};
use super::super::error::CoreErrorCode;
use super::super::runtime::{CoreRuntime, subscribe_event_bus};
use super::super::system::{on_app_lifecycle_changed, shutdown_core_sdk};
use super::super::tests::mock_wire::{
    accept_ws_hello, read_http_req, recv_ws_envelope, send_ws_body, wait_for_event, write_http_json,
};
use super::super::tests::runtime_test_lock;
use super::init_authed_and_connect_ws;

#[tokio::test]
async fn sfu_viewport_250ms_debounce_minimize_pause_reconnect_media_and_kick_work() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http");
    let http_addr = http_listener.local_addr().expect("http addr");
    let http_srv = tokio::spawn(async move {
        let (mut sock, _) = http_listener.accept().await.expect("accept");
        let _ = read_http_req(&mut sock).await;
        write_http_json(
            &mut sock,
            "200 OK",
            r#"{"room_id":"sfu-conv-vp","sfu_endpoint":"wss://sfu.vp","call_join_token":"vp-jwt","expires_in_secs":300}"#,
        )
        .await;
    });

    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let pause_count = Arc::new(AtomicUsize::new(0));
    let reconnect_count = Arc::new(AtomicUsize::new(0));
    let ws_srv = tokio::spawn(run_vp_ws_server(
        ws_listener,
        Arc::clone(&pause_count),
        Arc::clone(&reconnect_count),
    ));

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
    sfu_send_control("sfu-conv-vp".to_owned(), "JOIN".to_owned(), "{}".to_owned())
        .await
        .expect("join ctrl");
    let _ = wait_for_event(
        &mut rx,
        |e| matches!(e, CoreEvent::SfuEventReceived { event_type, json_payload, .. } if event_type == "NEW_PRODUCER" && json_payload.contains("vid-2")),
    )
    .await;

    exercise_vp_debounce_and_minimize(&rt, &pause_count).await;
    exercise_vp_reconnect_and_kick(&rt, &mut rx, &reconnect_count).await;

    http_srv.await.expect("http");
    ws_srv.await.expect("ws");
    shutdown_core_sdk().await.expect("shutdown");
}

async fn exercise_vp_debounce_and_minimize(rt: &CoreRuntime, pause_count: &AtomicUsize) {
    sfu_update_viewport(
        "sfu-conv-vp".to_owned(),
        vec!["vid-1".to_owned(), "vid-2".to_owned()],
        false,
    )
    .await
    .expect("vp 1");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(pause_count.load(Ordering::SeqCst), 0);

    sfu_update_viewport("sfu-conv-vp".to_owned(), vec!["vid-1".to_owned()], false)
        .await
        .expect("vp 2");
    tokio::time::sleep(Duration::from_millis(340)).await;
    assert_eq!(pause_count.load(Ordering::SeqCst), 1);

    on_app_lifecycle_changed(AppLifecyclePhase::Background)
        .await
        .expect("minimize");
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(pause_count.load(Ordering::SeqCst) >= 2);
    assert!(rt.call_state().has_active_call());

    on_app_lifecycle_changed(AppLifecyclePhase::Foreground)
        .await
        .expect("foreground");
}

async fn exercise_vp_reconnect_and_kick(
    rt: &CoreRuntime,
    rx: &mut Receiver<CoreEvent>,
    reconnect_count: &AtomicUsize,
) {
    let _ = wait_for_event(
        rx,
        |e| matches!(e, CoreEvent::SfuEventReceived { event_type, .. } if event_type == "RECONNECT_MEDIA"),
    )
    .await;
    let kicked_ev = wait_for_event(
        rx,
        |e| matches!(e, CoreEvent::SfuEventReceived { event_type, peer_user_id, .. } if event_type == "PEER_KICKED" && peer_user_id == "u-sfu-3"),
    )
    .await;
    assert!(matches!(kicked_ev, CoreEvent::SfuEventReceived { .. }));
    assert!(reconnect_count.load(Ordering::SeqCst) >= 1);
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

async fn run_vp_ws_server(
    ws_listener: TcpListener,
    pause_count: Arc<AtomicUsize>,
    reconnect_count: Arc<AtomicUsize>,
) {
    let (tcp, _) = ws_listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_ws_hello(&mut ws, None).await;
    emit_vp_initial_events(&mut ws).await;

    let mut sent_reconnect = false;
    while let Ok((corr, body)) =
        tokio::time::timeout(Duration::from_secs(3), recv_ws_envelope(&mut ws)).await
    {
        let wire_payload::Body::SfuControlRequest(req) = body else {
            continue;
        };
        if handle_vp_ws_ctrl(
            &mut ws,
            corr,
            req,
            &pause_count,
            &reconnect_count,
            &mut sent_reconnect,
        )
        .await
        {
            break;
        }
    }
}

async fn emit_vp_initial_events<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (join_corr, _) = recv_ws_envelope(ws).await;
    send_ws_body(
        ws,
        join_corr,
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse {
            room_id: "sfu-conv-vp".to_owned(),
            action: "JOIN".to_owned(),
            json_result: b"{}".to_vec(),
        }),
    )
    .await;
    send_ws_body(
        ws,
        0,
        wire_payload::Body::SfuEvent(proto::SfuEvent {
            room_id: "sfu-conv-vp".to_owned(),
            event_type: "MEDIA_READY".to_owned(),
            peer_user_id: String::new(),
            json_payload: Vec::new(),
        }),
    )
    .await;
    for (pid, cid, kind) in [
        ("aud-1", "audio-1", "audio"),
        ("vid-1", "vc-vid-1", "video"),
        ("vid-2", "vc-vid-2", "video"),
    ] {
        let payload = format!(r#"{{"producer_id":"{pid}","consumer_id":"{cid}","kind":"{kind}"}}"#);
        send_ws_body(
            ws,
            0,
            wire_payload::Body::SfuEvent(proto::SfuEvent {
                room_id: "sfu-conv-vp".to_owned(),
                event_type: "NEW_PRODUCER".to_owned(),
                peer_user_id: "u-peer".to_owned(),
                json_payload: payload.into_bytes(),
            }),
        )
        .await;
    }
}

async fn send_sfu_ctrl_ok<S>(ws: &mut S, corr: u64, req: &proto::SfuControlRequest)
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    send_ws_body(
        ws,
        corr,
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse {
            room_id: req.room_id.clone(),
            action: req.action.clone(),
            json_result: b"{}".to_vec(),
        }),
    )
    .await;
}

async fn handle_vp_ws_ctrl<S>(
    ws: &mut S,
    corr: u64,
    req: proto::SfuControlRequest,
    pause_count: &AtomicUsize,
    reconnect_count: &AtomicUsize,
    sent_reconnect: &mut bool,
) -> bool
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let params: Value = serde_json::from_slice(&req.json_params).unwrap_or(Value::Null);
    if req.action == "PAUSE_CONSUMER" {
        assert_ne!(
            params.get("producer_id").and_then(Value::as_str),
            Some("aud-1")
        );
        pause_count.fetch_add(1, Ordering::SeqCst);
    } else if req.action == "RESUME_CONSUMER" && !*sent_reconnect {
        *sent_reconnect = true;
        send_sfu_ctrl_ok(ws, corr, &req).await;
        send_ws_body(
            ws,
            0,
            wire_payload::Body::ReconnectMedia(proto::ReconnectMedia {
                room_id: "sfu-conv-vp".to_owned(),
                jitter_ms: 40,
                reason: "SFU_WORKER_RESTART".to_owned(),
            }),
        )
        .await;
        return false;
    } else if req.action == "JOIN" && params.get("reconnect") == Some(&Value::Bool(true)) {
        reconnect_count.fetch_add(1, Ordering::SeqCst);
    }
    send_sfu_ctrl_ok(ws, corr, &req).await;
    if *sent_reconnect && reconnect_count.load(Ordering::SeqCst) >= 1 {
        send_ws_body(
            ws,
            0,
            wire_payload::Body::SfuEvent(proto::SfuEvent {
                room_id: "sfu-conv-vp".to_owned(),
                event_type: "PEER_KICKED".to_owned(),
                peer_user_id: "u-sfu-3".to_owned(),
                json_payload: Vec::new(),
            }),
        )
        .await;
        return true;
    }
    false
}

//! Group SFU join/leave/capacity and Make-Before-Break P2P-to-SFU upgrade FRB API tests.

use std::time::Duration;

use futures_util::StreamExt as _;
use serde_json::Value;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::call_fsm::CallState;

use super::super::calls::{
    call_join_group_sfu, call_leave_group_sfu, call_start_1to1, call_update_media_state,
    call_upgrade_to_sfu, sfu_send_control,
};
use super::super::dto::CoreEvent;
use super::super::dto_calls::{CallMediaKindDto, CallMediaStateDto};
use super::super::error::CoreErrorCode;
use super::super::runtime::subscribe_event_bus;
use super::super::system::shutdown_core_sdk;
use super::super::tests::mock_wire::{
    accept_ws_hello, read_http_req, recv_ws_envelope, send_ws_body, wait_for_event, write_http_json,
};
use super::super::tests::runtime_test_lock;
use super::init_authed_and_connect_ws;

#[tokio::test]
async fn call_join_group_sfu_send_control_leave_and_capacity_reached_work() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http");
    let http_addr = http_listener.local_addr().expect("http addr");
    let http_srv = tokio::spawn(serve_group_token_http(http_listener));
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let ws_srv = tokio::spawn(run_group_join_leave_ws_server(ws_listener));

    let dir = TempDir::new().expect("tempdir");
    let mut rx = subscribe_event_bus();
    let rt = init_authed_and_connect_ws(
        &dir,
        &format!("http://{http_addr}"),
        &format!("ws://{ws_addr}/v1/ws"),
        "u-sfu-1",
        &mut rx,
    )
    .await;

    // Act & Assert
    let info = call_join_group_sfu("conv-g1".to_owned(), true)
        .await
        .expect("join group sfu");
    assert_eq!(info.room_id, "sfu-conv-g1");
    assert_eq!(info.call_join_token, "ed25519-join-jwt");
    assert!(rt.call_state().has_active_call());

    let join_res = sfu_send_control(
        "sfu-conv-g1".to_owned(),
        "JOIN".to_owned(),
        r#"{"device_id":"dev-sfu-1"}"#.to_owned(),
    )
    .await
    .expect("sfu join control");
    assert!(join_res.contains(r#""joined":true"#));

    call_leave_group_sfu("sfu-conv-g1".to_owned())
        .await
        .expect("leave group sfu");
    assert!(!rt.call_state().has_active_call());

    let full_err = call_join_group_sfu("conv-full".to_owned(), true)
        .await
        .expect_err("room capacity reached");
    assert_eq!(full_err.code, CoreErrorCode::RoomCapacityReached);

    http_srv.await.expect("http");
    ws_srv.await.expect("ws");
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn call_upgrade_to_sfu_handles_reject_rollback_and_make_before_break_handoff() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let ws_srv = tokio::spawn(run_mbb_ws_server(ws_listener));

    let dir = TempDir::new().expect("tempdir");
    let mut rx = subscribe_event_bus();
    let rt = init_authed_and_connect_ws(
        &dir,
        "http://127.0.0.1:9",
        &format!("ws://{ws_addr}/v1/ws"),
        "u-sfu-2",
        &mut rx,
    )
    .await;

    // Act & Assert: P2P established, first upgrade declined -> rollback, second succeeds -> ActiveSfu
    let call_id = call_start_1to1(
        "conv-p2p".to_owned(),
        CallMediaKindDto::Video,
        "v=0-offer".to_owned(),
    )
    .await
    .expect("start p2p");
    let _ = wait_for_event(
        &mut rx,
        |e| matches!(e, CoreEvent::CallSignalReceived { event } if event.event_type == "MEDIA_CONNECTED"),
    )
    .await;

    let rej_err = call_upgrade_to_sfu(call_id.clone(), vec!["u-3".to_owned()])
        .await
        .expect_err("declined invite must roll back");
    assert_eq!(rej_err.code, CoreErrorCode::Conflict);
    assert_eq!(rt.call_state().current_state(), CallState::Active);

    let join_info = call_upgrade_to_sfu(call_id.clone(), vec!["u-3".to_owned()])
        .await
        .expect("upgrade succeeds");
    assert_eq!(join_info.room_id, "sfu-mbb-1");
    assert_eq!(rt.call_state().current_state(), CallState::UpgradingToSfu);

    sfu_send_control("sfu-mbb-1".to_owned(), "JOIN".to_owned(), "{}".to_owned())
        .await
        .expect("sfu join");
    let _ = wait_for_event(
        &mut rx,
        |e| matches!(e, CoreEvent::SfuEventReceived { event_type, .. } if event_type == "MEDIA_READY"),
    )
    .await;
    assert_eq!(rt.call_state().current_state(), CallState::ActiveSfu);

    call_update_media_state(
        call_id,
        CallMediaStateDto {
            mic_muted: false,
            camera_enabled: true,
            screen_share_active: true,
            audio_first_fallback_active: false,
        },
    )
    .await
    .expect("screen share update");

    ws_srv.await.expect("ws");
    shutdown_core_sdk().await.expect("shutdown");
}

async fn serve_group_token_http(listener: TcpListener) {
    let mut token_requests = 0_usize;
    while token_requests < 2 {
        let (mut sock, _) = listener.accept().await.expect("accept http");
        let req = read_http_req(&mut sock).await;
        if req.starts_with("GET /api/v1/calls/active ") {
            write_http_json(
                &mut sock,
                "200 OK",
                r#"{"server_time_ms":0,"active_p2p_call":null,"active_sfu_rooms":[]}"#,
            )
            .await;
        } else if req.starts_with("POST /api/v1/calls/conv-g1/sfu-token ") {
            token_requests += 1;
            write_http_json(
                &mut sock,
                "200 OK",
                r#"{"room_id":"sfu-conv-g1","sfu_endpoint":"wss://sfu.example","call_join_token":"ed25519-join-jwt","expires_in_secs":300,"can_publish":true,"can_screen_share":true}"#,
            )
            .await;
        } else if req.starts_with("POST /api/v1/calls/conv-full/sfu-token ") {
            token_requests += 1;
            write_http_json(
                &mut sock,
                "409 Conflict",
                r#"{"error_code":"ROOM_CAPACITY_REACHED","message":"room full"}"#,
            )
            .await;
        } else {
            write_http_json(&mut sock, "404 Not Found", "{}").await;
        }
    }
}

async fn run_group_join_leave_ws_server(ws_listener: TcpListener) {
    let (tcp, _) = ws_listener.accept().await.expect("accept ws");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_ws_hello(&mut ws, None).await;

    let (join_corr, join_body) = recv_ws_envelope(&mut ws).await;
    let join_req = match join_body {
        wire_payload::Body::SfuControlRequest(req) => Some(req),
        _ => None,
    }
    .expect("expected JOIN SfuControlRequest");
    assert_join_req(
        &join_req,
        "sfu-conv-g1",
        "ed25519-join-jwt",
        Some("dev-sfu-1"),
    );
    send_ws_body(
        &mut ws,
        join_corr,
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse {
            room_id: "sfu-conv-g1".to_owned(),
            action: "JOIN".to_owned(),
            json_result: br#"{"joined":true,"peers":3}"#.to_vec(),
        }),
    )
    .await;

    let (leave_corr, leave_body) = recv_ws_envelope(&mut ws).await;
    let leave_req = match leave_body {
        wire_payload::Body::SfuControlRequest(req) => Some(req),
        _ => None,
    }
    .expect("expected LEAVE SfuControlRequest");
    assert_eq!(leave_req.action, "LEAVE");
    send_ws_body(
        &mut ws,
        leave_corr,
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse {
            room_id: "sfu-conv-g1".to_owned(),
            action: "LEAVE".to_owned(),
            json_result: b"{}".to_vec(),
        }),
    )
    .await;
    // Keep WS alive while client tests 409 ROOM_CAPACITY_REACHED on a second conversation.
    let _ = tokio::time::timeout(Duration::from_millis(500), ws.next()).await;
}

async fn run_mbb_ws_server(ws_listener: TcpListener) {
    let (tcp, _) = ws_listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_ws_hello(&mut ws, None).await;

    let inv = match recv_ws_envelope(&mut ws).await.1 {
        wire_payload::Body::CallInvite(v) => Some(v),
        _ => None,
    }
    .expect("expected CallInvite");
    send_ws_body(
        &mut ws,
        0,
        wire_payload::Body::CallAnswer(proto::CallAnswer {
            call_id: inv.call_id.clone(),
            callee_device_id: "dev-peer".to_owned(),
            sdp_answer: "v=0-ans".to_owned(),
        }),
    )
    .await;

    run_mbb_ws_upgrade_step(&mut ws, &inv.call_id).await;
    finish_mbb_ws_join_and_media(&mut ws).await;
}

async fn run_mbb_ws_upgrade_step<S>(ws: &mut S, call_id: &str)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let inv3_rej = match recv_ws_envelope(ws).await.1 {
        wire_payload::Body::CallInviteThirdParty(v) => Some(v),
        _ => None,
    }
    .expect("expected first CallInviteThirdParty");
    assert_eq!(inv3_rej.call_id, call_id);
    send_ws_body(
        ws,
        0,
        wire_payload::Body::CallReject(proto::CallReject {
            call_id: format!("{call_id}:sfu-inv-1"),
            reason: "DECLINED".to_owned(),
        }),
    )
    .await;

    let inv3_ok = match recv_ws_envelope(ws).await.1 {
        wire_payload::Body::CallInviteThirdParty(v) => Some(v),
        _ => None,
    }
    .expect("expected second CallInviteThirdParty");
    assert_eq!(inv3_ok.invite_user_ids, vec!["u-3".to_owned()]);
    send_ws_body(
        ws,
        0,
        wire_payload::Body::CallUpgradeToSfu(proto::CallUpgradeToSfu {
            call_id: call_id.to_owned(),
            room_id: "sfu-mbb-1".to_owned(),
            sfu_signaling_endpoint: "wss://sfu.mbb".to_owned(),
            call_join_token: "mbb-join-jwt".to_owned(),
            participant_user_ids: vec!["u-sfu-2".into(), "u-peer".into(), "u-3".into()],
        }),
    )
    .await;
}

async fn finish_mbb_ws_join_and_media<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (ctrl_corr, ctrl_body) = recv_ws_envelope(ws).await;
    let mbb_join = match ctrl_body {
        wire_payload::Body::SfuControlRequest(r) => Some(r),
        _ => None,
    }
    .expect("expected MBB JOIN SfuControlRequest");
    assert_join_req(&mbb_join, "sfu-mbb-1", "mbb-join-jwt", None);
    send_ws_body(
        ws,
        ctrl_corr,
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse {
            room_id: "sfu-mbb-1".to_owned(),
            action: "JOIN".to_owned(),
            json_result: b"{}".to_vec(),
        }),
    )
    .await;
    send_ws_body(
        ws,
        0,
        wire_payload::Body::SfuEvent(proto::SfuEvent {
            room_id: "sfu-mbb-1".to_owned(),
            event_type: "MEDIA_READY".to_owned(),
            peer_user_id: String::new(),
            json_payload: Vec::new(),
        }),
    )
    .await;
    let media = match recv_ws_envelope(ws).await.1 {
        wire_payload::Body::CallMediaStateUpdate(m) => Some(m),
        _ => None,
    }
    .expect("expected CallMediaStateUpdate");
    assert!(media.screen_share_active);
}

fn assert_join_req(
    req: &proto::SfuControlRequest,
    expected_room: &str,
    expected_token: &str,
    expected_device: Option<&str>,
) {
    assert_eq!(req.room_id, expected_room);
    assert_eq!(req.action, "JOIN");
    assert_eq!(req.call_join_token, expected_token);
    let parsed: Value = serde_json::from_slice(&req.json_params).expect("join json_params");
    assert_eq!(
        parsed.get("call_join_token").and_then(Value::as_str),
        Some(expected_token)
    );
    if let Some(dev) = expected_device {
        assert_eq!(parsed.get("device_id").and_then(Value::as_str), Some(dev));
    }
}

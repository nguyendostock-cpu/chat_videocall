//! Outgoing and inbound 1-1 P2P call signaling round-trip tests over loopback WebSocket.

use chrono::Utc;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::broadcast::Receiver;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use super::super::calls::{
    call_answer, call_hangup, call_reject, call_send_ice_candidate, call_send_ice_restart,
    call_start_1to1, call_update_media_state,
};
use super::super::dto::{ConnectionStateDto, CoreEvent};
use super::super::dto_calls::{CallMediaKindDto, CallMediaStateDto, IceCandidateDto};
use super::super::runtime::subscribe_event_bus;
use super::super::system::shutdown_core_sdk;
use super::super::tests::mock_wire::{
    accept_ws_hello, recv_ws_envelope, send_ws_body, wait_for_conn_state, wait_for_event,
};
use super::super::tests::runtime_test_lock;
use super::safety_and_ice::init_authed_runtime;

#[tokio::test]
async fn call_signaling_apis_and_inbound_ws_call_events_round_trip() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let ws_srv = tokio::spawn(run_call_round_trip_ws_server(ws_listener));

    let dir = TempDir::new().expect("tempdir");
    let mut rx = subscribe_event_bus();
    let rt = init_authed_runtime(
        &dir,
        "http://127.0.0.1:9",
        &format!("ws://{ws_addr}/v1/ws"),
        "u-call-1",
        "dev-call-1",
    )
    .await;
    rt.spawn_connect_ws_if_ready();
    wait_for_conn_state(&mut rx, ConnectionStateDto::Connected).await;

    // Act & Assert
    drive_outgoing_call_flow(&mut rx).await;
    drive_inbound_call_flow(&mut rx).await;
    ws_srv.await.expect("ws server");
    shutdown_core_sdk().await.expect("shutdown");
}

async fn run_call_round_trip_ws_server(listener: TcpListener) {
    let (tcp, _) = listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_ws_hello(&mut ws, None).await;
    verify_outgoing_call_frames(&mut ws).await;
    run_inbound_invites_on_ws(&mut ws).await;
}

async fn verify_outgoing_call_frames<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let invite_id = match recv_ws_envelope(ws).await.1 {
        wire_payload::Body::CallInvite(inv) => Some(inv.call_id),
        _ => None,
    }
    .expect("expected CallInvite");
    send_ws_body(
        ws,
        0,
        wire_payload::Body::CallAnswer(proto::CallAnswer {
            call_id: invite_id.clone(),
            callee_device_id: "dev-remote".to_owned(),
            sdp_answer: "v=0-remote-answer".to_owned(),
        }),
    )
    .await;
    verify_mid_call_and_hangup_frames(ws, &invite_id).await;
}

async fn verify_mid_call_and_hangup_frames<S>(ws: &mut S, invite_id: &str)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let cand_ok = matches!(
        recv_ws_envelope(ws).await.1,
        wire_payload::Body::CallIceCandidate(c) if c.call_id == invite_id
    );
    let restart_ok = matches!(
        recv_ws_envelope(ws).await.1,
        wire_payload::Body::CallIceRestart(r) if r.call_id == invite_id
    );
    let media_ok = matches!(
        recv_ws_envelope(ws).await.1,
        wire_payload::Body::CallMediaStateUpdate(m)
            if m.call_id == invite_id && m.mic_muted && m.audio_first_fallback_active
    );
    let hangup_ok = matches!(
        recv_ws_envelope(ws).await.1,
        wire_payload::Body::CallHangup(h) if h.call_id == invite_id
    );
    assert!(cand_ok && restart_ok && media_ok && hangup_ok);
}

async fn run_inbound_invites_on_ws<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    send_ws_body(
        ws,
        0,
        wire_payload::Body::CallInvite(proto::CallInvite {
            call_id: "call-in-99".to_owned(),
            conversation_id: "conv-1".to_owned(),
            caller_user_id: "u-peer".to_owned(),
            caller_device_id: "dev-peer".to_owned(),
            media_kind: proto::CallMediaKind::Video as i32,
            sdp_offer: "v=0-peer-offer".to_owned(),
            created_at_ms: Utc::now().timestamp_millis(),
        }),
    )
    .await;
    let ans_ok = matches!(
        recv_ws_envelope(ws).await.1,
        wire_payload::Body::CallAnswer(a) if a.call_id == "call-in-99"
    );
    send_ws_body(
        ws,
        0,
        wire_payload::Body::CallHangup(proto::CallHangup {
            call_id: "call-in-99".to_owned(),
            reason: "NORMAL".to_owned(),
        }),
    )
    .await;
    send_ws_body(
        ws,
        0,
        wire_payload::Body::CallInvite(proto::CallInvite {
            call_id: "call-in-100".to_owned(),
            conversation_id: "conv-1".to_owned(),
            caller_user_id: "u-peer".to_owned(),
            caller_device_id: "dev-peer".to_owned(),
            media_kind: proto::CallMediaKind::Audio as i32,
            sdp_offer: "v=0-peer-offer-2".to_owned(),
            created_at_ms: Utc::now().timestamp_millis(),
        }),
    )
    .await;
    let rej_ok = matches!(
        recv_ws_envelope(ws).await.1,
        wire_payload::Body::CallReject(r) if r.call_id == "call-in-100"
    );
    assert!(ans_ok && rej_ok);
}

async fn drive_outgoing_call_flow(rx: &mut Receiver<CoreEvent>) {
    let call_id = call_start_1to1(
        "conv-1".to_owned(),
        CallMediaKindDto::Video,
        "v=0-offer".to_owned(),
    )
    .await
    .expect("start");
    let ans_ev = wait_for_event(
        rx,
        |e| matches!(e, CoreEvent::CallSignalReceived { event } if event.event_type == "ANSWER"),
    )
    .await;
    assert!(matches!(
        ans_ev,
        CoreEvent::CallSignalReceived { event } if event.call_id == call_id
    ));
    call_send_ice_candidate(
        call_id.clone(),
        IceCandidateDto {
            candidate: "candidate:1 1 UDP 1 192.0.2.1 5000 typ host".to_owned(),
            sdp_mid: "0".to_owned(),
            sdp_mline_index: 0,
        },
    )
    .await
    .expect("ice cand");
    call_send_ice_restart(call_id.clone(), "v=0-restart".to_owned(), false)
        .await
        .expect("ice restart");
    call_update_media_state(
        call_id.clone(),
        CallMediaStateDto {
            mic_muted: true,
            camera_enabled: false,
            screen_share_active: false,
            audio_first_fallback_active: true,
        },
    )
    .await
    .expect("media state");
    call_hangup(call_id, "NORMAL".to_owned())
        .await
        .expect("hangup");
}

async fn drive_inbound_call_flow(rx: &mut Receiver<CoreEvent>) {
    let _ = wait_for_event(rx, |e| {
        matches!(
            e,
            CoreEvent::CallSignalReceived { event }
                if event.call_id == "call-in-99" && event.event_type == "INCOMING_INVITE"
        )
    })
    .await;
    call_answer("call-in-99".to_owned(), "v=0-local-ans".to_owned())
        .await
        .expect("answer");
    let _ = wait_for_event(rx, |e| {
        matches!(
            e,
            CoreEvent::CallSignalReceived { event }
                if event.call_id == "call-in-99" && event.event_type == "HANGUP"
        )
    })
    .await;
    let _ = wait_for_event(rx, |e| {
        matches!(
            e,
            CoreEvent::CallSignalReceived { event }
                if event.call_id == "call-in-100" && event.event_type == "INCOMING_INVITE"
        )
    })
    .await;
    call_reject("call-in-100".to_owned(), "DECLINED".to_owned())
        .await
        .expect("reject");
}

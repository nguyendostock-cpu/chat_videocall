//! Live mock HTTP/WS tests for Phase 3 SFU FRB APIs (`WP-28b`: group calls, Make-Before-Break,
//! `250 ms` viewport debounce & background video pause, `ReconnectMedia`, and `PEER_KICKED`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::Value;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::broadcast::Receiver;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::call_fsm::CallState;
use crate::secrets::SecretString;
use crate::transport::ws_client::{decode_envelope_async, encode_envelope_async};

use super::calls::{
    call_join_group_sfu, call_leave_group_sfu, call_start_1to1, call_update_media_state,
    call_upgrade_to_sfu, sfu_send_control, sfu_update_viewport,
};
use super::dto::{
    AppLifecyclePhase, ClientPlatform, ConnectionStateDto, CoreEvent, CoreInitConfig,
};
use super::dto_calls::{CallMediaKindDto, CallMediaStateDto};
use super::error::CoreErrorCode;
use super::runtime::{CoreRuntime, get_runtime, subscribe_event_bus};
use super::system::{
    init_core_sdk, on_app_lifecycle_changed, set_mobile_secret_tokens, shutdown_core_sdk,
};
use super::tests::runtime_test_lock;

fn test_cfg(dir: &TempDir, http_url: &str, ws_url: &str) -> CoreInitConfig {
    CoreInitConfig {
        db_dir_path: dir.path().join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: dir.path().join("media").to_string_lossy().into_owned(),
        server_base_url: http_url.to_owned(),
        ws_url: ws_url.to_owned(),
        platform: ClientPlatform::Android,
        app_version: "0.3.0".to_owned(),
        device_name: "wp28b-test".to_owned(),
        mobile_db_key_hex: None,
    }
}

async fn read_http(sock: &mut tokio::net::TcpStream) -> String {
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

async fn write_http(sock: &mut tokio::net::TcpStream, status: &str, body: &str) {
    let raw = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(raw.as_bytes()).await.expect("write");
}

async fn send_ws<S>(ws: &mut S, corr_id: u64, body: wire_payload::Body)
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
    ws.send(WsMessage::Binary(bytes)).await.expect("send");
}

async fn recv_ws_envelope<S>(ws: &mut S) -> (u64, wire_payload::Body)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    loop {
        let frame = ws.next().await.expect("frame").expect("ws ok");
        let WsMessage::Binary(bin) = frame else {
            continue;
        };
        let dec = decode_envelope_async(bin).await.expect("decode");
        match dec.payload.body.expect("body") {
            wire_payload::Body::SyncWatermarksRequest(_) => {
                send_ws(
                    ws,
                    dec.correlation_id,
                    wire_payload::Body::SyncWatermarksResponse(
                        proto::SyncWatermarksResponse::default(),
                    ),
                )
                .await;
            }
            other => return (dec.correlation_id, other),
        }
    }
}

async fn accept_hello<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (corr_id, _) = recv_ws_envelope(ws).await;
    send_ws(
        ws,
        corr_id,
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

async fn wait_event<F>(rx: &mut Receiver<CoreEvent>, mut pred: F) -> CoreEvent
where
    F: FnMut(&CoreEvent) -> bool,
{
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(ev) = rx.recv().await
                && pred(&ev)
            {
                return ev;
            }
        }
    })
    .await
    .expect("timed out waiting for CoreEvent")
}

async fn init_authed_and_connect_ws(
    dir: &TempDir,
    http_url: &str,
    ws_url: &str,
    user_id: &str,
    rx: &mut Receiver<CoreEvent>,
) -> Arc<CoreRuntime> {
    init_core_sdk(test_cfg(dir, http_url, ws_url))
        .await
        .expect("init");
    let rt = get_runtime().expect("rt");
    rt.persist_session_identity(user_id, "dev-sfu-1")
        .await
        .expect("persist");
    set_mobile_secret_tokens(Some("rt-sfu-1".to_owned())).expect("hydrate");
    rt.http().set_session_credentials(
        Some(SecretString::new("jwt-sfu-1")),
        Some("dev-sfu-1".to_owned()),
    );
    rt.spawn_connect_ws_if_ready();
    let _ = wait_event(rx, |e| {
        matches!(
            e,
            CoreEvent::ConnectionStateChanged {
                state: ConnectionStateDto::Connected
            }
        )
    })
    .await;
    rt
}

async fn serve_group_token_http(listener: TcpListener) {
    for _ in 0..2 {
        let (mut sock, _) = listener.accept().await.expect("accept http");
        let req = read_http(&mut sock).await;
        if req.starts_with("POST /api/v1/calls/conv-g1/sfu-token ") {
            write_http(
                &mut sock,
                "200 OK",
                r#"{"room_id":"sfu-conv-g1","sfu_endpoint":"wss://sfu.example","call_join_token":"ed25519-join-jwt","expires_in_secs":300,"can_publish":true,"can_screen_share":true}"#,
            )
            .await;
        } else if req.starts_with("POST /api/v1/calls/conv-full/sfu-token ") {
            write_http(
                &mut sock,
                "409 Conflict",
                r#"{"error_code":"ROOM_CAPACITY_REACHED","message":"room full"}"#,
            )
            .await;
        } else {
            write_http(&mut sock, "404 Not Found", "{}").await;
        }
    }
}

async fn run_group_join_leave_ws_server(ws_listener: TcpListener) {
    let (tcp, _) = ws_listener.accept().await.expect("accept ws");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_hello(&mut ws).await;

    let (join_corr, join_body) = recv_ws_envelope(&mut ws).await;
    let join_req = match join_body {
        wire_payload::Body::SfuControlRequest(req) => Some(req),
        _ => None,
    }
    .expect("expected JOIN SfuControlRequest");
    assert_eq!(join_req.room_id, "sfu-conv-g1");
    assert_eq!(join_req.action, "JOIN");
    assert_eq!(join_req.call_join_token, "ed25519-join-jwt");
    send_ws(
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
    send_ws(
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

#[tokio::test]
async fn call_join_group_sfu_send_control_leave_and_capacity_reached_work() {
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
    send_ws(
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
    send_ws(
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
    assert!(matches!(
        ctrl_body,
        wire_payload::Body::SfuControlRequest(ref r) if r.action == "JOIN" && r.room_id == "sfu-mbb-1"
    ));
    send_ws(
        ws,
        ctrl_corr,
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse {
            room_id: "sfu-mbb-1".to_owned(),
            action: "JOIN".to_owned(),
            json_result: b"{}".to_vec(),
        }),
    )
    .await;
    send_ws(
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

async fn run_mbb_ws_server(ws_listener: TcpListener) {
    let (tcp, _) = ws_listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_hello(&mut ws).await;

    let inv = match recv_ws_envelope(&mut ws).await.1 {
        wire_payload::Body::CallInvite(v) => Some(v),
        _ => None,
    }
    .expect("expected CallInvite");
    send_ws(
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

#[tokio::test]
async fn call_upgrade_to_sfu_handles_reject_rollback_and_make_before_break_handoff() {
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

    let call_id = call_start_1to1(
        "conv-p2p".to_owned(),
        CallMediaKindDto::Video,
        "v=0-offer".to_owned(),
    )
    .await
    .expect("start p2p");
    let _ = wait_event(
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
    let _ = wait_event(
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

async fn emit_vp_initial_events<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (join_corr, _) = recv_ws_envelope(ws).await;
    send_ws(
        ws,
        join_corr,
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse {
            room_id: "sfu-conv-vp".to_owned(),
            action: "JOIN".to_owned(),
            json_result: b"{}".to_vec(),
        }),
    )
    .await;
    send_ws(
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
        send_ws(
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
    send_ws(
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
        send_ws(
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
        send_ws(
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

async fn run_vp_ws_server(
    ws_listener: TcpListener,
    pause_count: Arc<AtomicUsize>,
    reconnect_count: Arc<AtomicUsize>,
) {
    let (tcp, _) = ws_listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_hello(&mut ws).await;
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
    let _ = wait_event(
        rx,
        |e| matches!(e, CoreEvent::SfuEventReceived { event_type, .. } if event_type == "RECONNECT_MEDIA"),
    )
    .await;
    let kicked_ev = wait_event(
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

#[tokio::test]
async fn sfu_viewport_250ms_debounce_minimize_pause_reconnect_media_and_kick_work() {
    let _guard = runtime_test_lock().lock().await;
    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http");
    let http_addr = http_listener.local_addr().expect("http addr");
    let http_srv = tokio::spawn(async move {
        let (mut sock, _) = http_listener.accept().await.expect("accept");
        let _ = read_http(&mut sock).await;
        write_http(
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

    let _ = call_join_group_sfu("conv-vp".to_owned(), true)
        .await
        .expect("join");
    sfu_send_control("sfu-conv-vp".to_owned(), "JOIN".to_owned(), "{}".to_owned())
        .await
        .expect("join ctrl");
    let _ = wait_event(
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

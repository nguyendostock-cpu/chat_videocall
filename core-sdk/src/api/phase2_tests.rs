//! Live mock HTTP/WS tests for Phase 2 FRB APIs (`WP-19b`: calls, ICE cache, Store Safety, push tokens).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::secrets::SecretString;
use crate::transport::ws_client::{decode_envelope_async, encode_envelope_async};

use super::auth::{delete_account, update_push_tokens};
use super::calls::{
    call_answer, call_hangup, call_reject, call_send_ice_candidate, call_send_ice_restart,
    call_start_1to1, call_update_media_state, get_ice_servers,
};
use super::contacts::report_abuse;
use super::dto::{ClientPlatform, ConnectionStateDto, CoreEvent, CoreInitConfig};
use super::dto_auth::AbuseReportInput;
use super::dto_calls::{CallMediaKindDto, CallMediaStateDto, IceCandidateDto};
use super::error::CoreErrorCode;
use super::runtime::{
    CoreRuntime, META_CURRENT_USER_ID, META_DEVICE_ID, get_runtime, subscribe_event_bus,
};
use super::system::{init_core_sdk, set_mobile_secret_tokens, shutdown_core_sdk};
use super::tests::runtime_test_lock;

fn test_cfg(dir: &TempDir, http_url: &str, ws_url: &str) -> CoreInitConfig {
    CoreInitConfig {
        db_dir_path: dir.path().join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: dir.path().join("media").to_string_lossy().into_owned(),
        server_base_url: http_url.to_owned(),
        ws_url: ws_url.to_owned(),
        platform: ClientPlatform::Android,
        app_version: "0.2.0".to_owned(),
        device_name: "wp19b-test".to_owned(),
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

async fn recv_ws_binary<S>(ws: &mut S) -> bytes::Bytes
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    loop {
        let frame = ws.next().await.expect("frame").expect("ws ok");
        if let WsMessage::Binary(b) = frame {
            return b;
        }
    }
}

async fn recv_ws_body<S>(ws: &mut S) -> wire_payload::Body
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    loop {
        let bin = recv_ws_binary(ws).await;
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
            other => return other,
        }
    }
}

async fn accept_hello_only<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let h = decode_envelope_async(recv_ws_binary(ws).await)
        .await
        .expect("dec hello");
    send_ws(
        ws,
        h.correlation_id,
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

async fn wait_event<F>(
    rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>,
    mut pred: F,
) -> CoreEvent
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

async fn serve_phase2_http_requests(listener: TcpListener, ice_hits: Arc<AtomicUsize>) {
    for _ in 0..5 {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let req = read_http(&mut sock).await;
        if req.starts_with("GET /api/v1/calls/ice-servers ") {
            ice_hits.fetch_add(1, Ordering::SeqCst);
            write_http(
                &mut sock,
                "200 OK",
                r#"{"ttl_secs":43200,"ice_servers":[{"urls":["stun:turn.example:3478"]},{"urls":["turns:turn.example:443?transport=tcp"],"username":"1700000:u1","credential":"hmac-cred"}]}"#,
            )
            .await;
        } else if req.starts_with("PUT /api/v1/devices/current/push-token ") {
            write_http(&mut sock, "204 No Content", "").await;
        } else if req.starts_with("POST /api/v1/reports ") {
            write_http(
                &mut sock,
                "201 Created",
                r#"{"report_id":"rep-001","status":"OPEN"}"#,
            )
            .await;
        } else if req.starts_with("DELETE /api/v1/users/me ") && req.contains("wrong-pw") {
            write_http(
                &mut sock,
                "403 Forbidden",
                r#"{"error_code":"FORBIDDEN","message":"wrong password"}"#,
            )
            .await;
        } else if req.starts_with("DELETE /api/v1/users/me ") && req.contains("right-pw") {
            write_http(&mut sock, "204 No Content", "").await;
        } else {
            write_http(&mut sock, "404 Not Found", "{}").await;
        }
    }
}

async fn init_authed_runtime(
    dir: &TempDir,
    http_url: &str,
    ws_url: &str,
    user_id: &str,
    device_id: &str,
) -> Arc<CoreRuntime> {
    init_core_sdk(test_cfg(dir, http_url, ws_url))
        .await
        .expect("init");
    let rt = get_runtime().expect("rt");
    rt.persist_session_identity(user_id, device_id)
        .await
        .expect("persist");
    set_mobile_secret_tokens(Some("rt-safe-1".to_owned())).expect("hydrate");
    rt.http().set_session_credentials(
        Some(SecretString::new("jwt-safe-1")),
        Some(device_id.to_owned()),
    );
    rt
}

#[tokio::test]
async fn get_ice_servers_caches_and_refreshes_plus_store_safety_and_push_tokens_work() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let ice_hits = Arc::new(AtomicUsize::new(0));
    let srv = tokio::spawn(serve_phase2_http_requests(listener, Arc::clone(&ice_hits)));
    let dir = TempDir::new().expect("tempdir");
    let rt = init_authed_runtime(
        &dir,
        &format!("http://{addr}"),
        "ws://127.0.0.1:9/v1/ws",
        "u-safe-1",
        "dev-safe-1",
    )
    .await;

    // Act
    let ice1 = get_ice_servers().await.expect("ice 1");
    let ice2 = get_ice_servers().await.expect("ice 2 cached");
    update_push_tokens(Some("fcm-tok".to_owned()), Some("voip-tok".to_owned()))
        .await
        .expect("push tokens");
    let report_id = report_abuse(AbuseReportInput {
        target_user_id: Some("u-bad".to_owned()),
        conversation_id: Some("conv-1".to_owned()),
        message_id: None,
        reason_code: "SPAM".to_owned(),
        details: Some("spam links".to_owned()),
    })
    .await
    .expect("report abuse");
    let bad_del = delete_account("wrong-pw".to_owned())
        .await
        .expect_err("wrong pw must fail");
    assert_eq!(rt.current_user_id().as_deref(), Some("u-safe-1"));
    delete_account("right-pw".to_owned())
        .await
        .expect("right pw deletes account");
    srv.await.expect("http server");

    // Assert
    assert_eq!((ice1.ice_servers.len(), ice2.ice_servers.len()), (2, 2));
    assert_eq!(ice_hits.load(Ordering::SeqCst), 1);
    assert_eq!(report_id, "rep-001");
    assert_eq!(bad_del.code, CoreErrorCode::Forbidden);
    assert!(rt.current_user_id().is_none());
    let reader = rt.storage().reader();
    assert!(
        reader
            .get_local_meta(META_CURRENT_USER_ID)
            .await
            .expect("u")
            .is_none()
    );
    assert!(
        reader
            .get_local_meta(META_DEVICE_ID)
            .await
            .expect("d")
            .is_none()
    );
    assert!(!rt.has_refresh_token().expect("has rt"));
    shutdown_core_sdk().await.expect("shutdown");
}

async fn verify_outgoing_call_frames<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let invite_id = match recv_ws_body(ws).await {
        wire_payload::Body::CallInvite(inv) => Some(inv.call_id),
        _ => None,
    }
    .expect("expected CallInvite");
    send_ws(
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
        recv_ws_body(ws).await,
        wire_payload::Body::CallIceCandidate(c) if c.call_id == invite_id
    );
    let restart_ok = matches!(
        recv_ws_body(ws).await,
        wire_payload::Body::CallIceRestart(r) if r.call_id == invite_id
    );
    let media_ok = matches!(
        recv_ws_body(ws).await,
        wire_payload::Body::CallMediaStateUpdate(m)
            if m.call_id == invite_id && m.mic_muted && m.audio_first_fallback_active
    );
    let hangup_ok = matches!(
        recv_ws_body(ws).await,
        wire_payload::Body::CallHangup(h) if h.call_id == invite_id
    );
    assert!(cand_ok && restart_ok && media_ok && hangup_ok);
}

async fn run_call_round_trip_ws_server(listener: TcpListener) {
    let (tcp, _) = listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_hello_only(&mut ws).await;
    verify_outgoing_call_frames(&mut ws).await;
    run_inbound_invites_on_ws(&mut ws).await;
}

async fn run_inbound_invites_on_ws<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    send_ws(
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
        recv_ws_body(ws).await,
        wire_payload::Body::CallAnswer(a) if a.call_id == "call-in-99"
    );
    send_ws(
        ws,
        0,
        wire_payload::Body::CallHangup(proto::CallHangup {
            call_id: "call-in-99".to_owned(),
            reason: "NORMAL".to_owned(),
        }),
    )
    .await;
    send_ws(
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
        recv_ws_body(ws).await,
        wire_payload::Body::CallReject(r) if r.call_id == "call-in-100"
    );
    assert!(ans_ok && rej_ok);
}

async fn drive_outgoing_call_flow(rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>) {
    let call_id = call_start_1to1(
        "conv-1".to_owned(),
        CallMediaKindDto::Video,
        "v=0-offer".to_owned(),
    )
    .await
    .expect("start");
    let ans_ev = wait_event(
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

async fn drive_inbound_call_flow(rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>) {
    let _ = wait_event(rx, |e| {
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
    let _ = wait_event(rx, |e| {
        matches!(
            e,
            CoreEvent::CallSignalReceived { event }
                if event.call_id == "call-in-99" && event.event_type == "HANGUP"
        )
    })
    .await;
    let _ = wait_event(rx, |e| {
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
    let _ = wait_event(&mut rx, |e| {
        matches!(
            e,
            CoreEvent::ConnectionStateChanged {
                state: ConnectionStateDto::Connected
            }
        )
    })
    .await;

    // Act & Assert
    drive_outgoing_call_flow(&mut rx).await;
    drive_inbound_call_flow(&mut rx).await;
    ws_srv.await.expect("ws server");
    shutdown_core_sdk().await.expect("shutdown");
}

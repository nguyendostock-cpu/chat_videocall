//! Unit tests for `core-sdk` Phase 2 Gate-3 remediation:
//! - `BLK-G3-P2-01`: Ignore `CallAnsweredElsewhere` for local winning device
//! - `BLK-G3-P2-03`: Auto-transition `Connecting -> Active` & emit `MEDIA_CONNECTED`
//! - `HRK-G3-P2-03`: Push-wake `"peer"` placeholder update on subsequent WS `CallInvite`

use std::sync::Arc;
use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::call_fsm::{CallCommand, CallMediaKind, CallState};
use crate::secrets::SecretString;
use crate::transport::ws_client::{decode_envelope_async, encode_envelope_async};

use super::call_events::handle_call_server_payload;
use super::calls::{call_answer, handle_incoming_call_push};
use super::dto::{ClientPlatform, ConnectionStateDto, CoreEvent, CoreInitConfig};
use super::dto_calls::CallMediaKindDto;
use super::runtime::{CoreRuntime, get_runtime, subscribe_event_bus};
use super::system::{init_core_sdk, set_mobile_secret_tokens, shutdown_core_sdk};
use super::tests::runtime_test_lock;

fn make_cfg(dir: &TempDir, ws_url: &str) -> CoreInitConfig {
    CoreInitConfig {
        db_dir_path: dir.path().join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: dir.path().join("media").to_string_lossy().into_owned(),
        server_base_url: "http://127.0.0.1:9".to_owned(),
        ws_url: ws_url.to_owned(),
        platform: ClientPlatform::Android,
        app_version: "0.2.0".to_owned(),
        device_name: "g3p2-test".to_owned(),
        mobile_db_key_hex: None,
    }
}

async fn init_test_runtime(
    dir: &TempDir,
    ws_url: &str,
    user_id: &str,
    device_id: &str,
) -> Arc<CoreRuntime> {
    init_core_sdk(make_cfg(dir, ws_url)).await.expect("init");
    let rt = get_runtime().expect("runtime");
    rt.persist_session_identity(user_id, device_id)
        .await
        .expect("persist");
    set_mobile_secret_tokens(Some("rt-g3p2".to_owned())).expect("hydrate");
    rt.http().set_session_credentials(
        Some(SecretString::new("jwt-g3p2")),
        Some(device_id.to_owned()),
    );
    rt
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

async fn run_answer_mock_ws(listener: TcpListener) {
    let (tcp, _) = listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    let hello = decode_envelope_async(recv_ws_binary(&mut ws).await)
        .await
        .expect("hello");
    send_ws(
        &mut ws,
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

    loop {
        let dec = decode_envelope_async(recv_ws_binary(&mut ws).await)
            .await
            .expect("decode");
        match dec.payload.body.expect("body") {
            wire_payload::Body::SyncWatermarksRequest(_) => {
                send_ws(
                    &mut ws,
                    dec.correlation_id,
                    wire_payload::Body::SyncWatermarksResponse(
                        proto::SyncWatermarksResponse::default(),
                    ),
                )
                .await;
            }
            wire_payload::Body::CallAnswer(ans) => {
                assert_eq!(ans.call_id, "call-ans-active");
                break;
            }
            _ => {}
        }
    }
}

async fn next_call_event(
    rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>,
    target_call_id: &str,
) -> (String, String) {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(CoreEvent::CallSignalReceived { event }) = rx.recv().await
                && event.call_id == target_call_id
            {
                return (event.event_type, event.payload_json);
            }
        }
    })
    .await
    .expect("timed out waiting for CallSignalReceived")
}

#[tokio::test]
async fn call_answer_transitions_to_active_and_emits_media_connected() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(run_answer_mock_ws(listener));

    let dir = TempDir::new().expect("tempdir");
    let mut rx = subscribe_event_bus();
    let rt = init_test_runtime(&dir, &format!("ws://{addr}/v1/ws"), "u-callee", "dev-win").await;
    rt.spawn_connect_ws_if_ready();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if matches!(
                rx.recv().await,
                Ok(CoreEvent::ConnectionStateChanged {
                    state: ConnectionStateDto::Connected
                })
            ) {
                break;
            }
        }
    })
    .await
    .expect("ws connected");

    let now_ms = Utc::now().timestamp_millis();
    let _ = rt
        .call_state()
        .handle_command(CallCommand::ReceiveIncomingInvite {
            call_id: "call-ans-active".to_owned(),
            conversation_id: "conv-1".to_owned(),
            local_user_id: "u-callee".to_owned(),
            local_device_id: "dev-win".to_owned(),
            caller_user_id: "u-caller".to_owned(),
            media_kind: CallMediaKind::Audio,
            sdp_offer: "v=0-offer".to_owned(),
            created_at_ms: now_ms,
            now_ms,
        })
        .expect("incoming");

    // Act
    call_answer("call-ans-active".to_owned(), "v=0-answer".to_owned())
        .await
        .expect("call_answer");
    let (ev_type, _) = next_call_event(&mut rx, "call-ans-active").await;
    srv.await.expect("ws server");

    // Assert
    assert_eq!(rt.call_state().current_state(), CallState::Active);
    assert_eq!(ev_type, "MEDIA_CONNECTED");
    shutdown_core_sdk().await.expect("shutdown");
}

fn seed_outgoing_call(rt: &CoreRuntime, call_id: &str, now_ms: i64) {
    let _ = rt
        .call_state()
        .handle_command(CallCommand::StartOutgoing {
            call_id: call_id.to_owned(),
            conversation_id: "conv-1".to_owned(),
            local_user_id: "u-caller".to_owned(),
            local_device_id: "dev-local".to_owned(),
            remote_user_id: "u-callee".to_owned(),
            media_kind: CallMediaKind::Video,
            sdp_offer: "v=0-offer".to_owned(),
            now_ms,
        })
        .expect("start outgoing");
}

#[tokio::test]
async fn ws_answer_activates_call_and_same_device_answered_elsewhere_is_ignored() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let dir = TempDir::new().expect("tempdir");
    let rt = init_test_runtime(&dir, "ws://127.0.0.1:9/v1/ws", "u-caller", "dev-local").await;
    let mut rx = subscribe_event_bus();
    let now_ms = Utc::now().timestamp_millis();
    seed_outgoing_call(&rt, "call-out-1", now_ms);

    // Act: WS CallAnswer -> Active + ANSWER + MEDIA_CONNECTED
    let handled_ans = handle_call_server_payload(
        &rt,
        wire_payload::Body::CallAnswer(proto::CallAnswer {
            call_id: "call-out-1".to_owned(),
            callee_device_id: "dev-remote".to_owned(),
            sdp_answer: "v=0-remote-answer".to_owned(),
        }),
        now_ms + 100,
    )
    .await;
    let (ev1, _) = next_call_event(&mut rx, "call-out-1").await;
    let (ev2, _) = next_call_event(&mut rx, "call-out-1").await;

    // Act: CallAnsweredElsewhere with SAME device_id must be ignored completely
    let handled_same = handle_call_server_payload(
        &rt,
        wire_payload::Body::CallAnsweredElsewhere(proto::CallAnsweredElsewhere {
            call_id: "call-out-1".to_owned(),
            winning_device_id: "dev-local".to_owned(),
        }),
        now_ms + 150,
    )
    .await;
    let state_after_same = rt.call_state().current_state();

    // Act: CallAnsweredElsewhere with DIFFERENT device_id must end call and emit event
    let handled_other = handle_call_server_payload(
        &rt,
        wire_payload::Body::CallAnsweredElsewhere(proto::CallAnsweredElsewhere {
            call_id: "call-out-1".to_owned(),
            winning_device_id: "dev-other".to_owned(),
        }),
        now_ms + 200,
    )
    .await;
    let (ev3, _) = next_call_event(&mut rx, "call-out-1").await;

    // Assert
    assert!(handled_ans && handled_same && handled_other);
    assert_eq!((ev1.as_str(), ev2.as_str()), ("ANSWER", "MEDIA_CONNECTED"));
    assert_eq!(state_after_same, CallState::Active);
    assert_eq!(rt.call_state().current_state(), CallState::Ended);
    assert_eq!(ev3, "ANSWERED_ELSEWHERE");
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn push_wake_peer_placeholder_updates_on_subsequent_ws_invite_with_real_sdp() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let dir = TempDir::new().expect("tempdir");
    let rt = init_test_runtime(&dir, "ws://127.0.0.1:9/v1/ws", "u-callee", "dev-mob").await;
    let mut rx = subscribe_event_bus();
    let now_ms = Utc::now().timestamp_millis();

    // Act: push wakes app first with placeholder "peer" and no SDP
    handle_incoming_call_push(
        "call-push-ws".to_owned(),
        "conv-9".to_owned(),
        "peer".to_owned(),
        "Caller".to_owned(),
        CallMediaKindDto::Audio,
        now_ms,
        None,
    )
    .await
    .expect("push wake");
    let (push_ev, _) = next_call_event(&mut rx, "call-push-ws").await;
    assert_eq!(rt.call_state().remote_user_id().as_deref(), Some("peer"));

    // Act: WS reconnect replays full CallInvite with real caller_user_id & sdp_offer
    let handled = handle_call_server_payload(
        &rt,
        wire_payload::Body::CallInvite(proto::CallInvite {
            call_id: "call-push-ws".to_owned(),
            conversation_id: "conv-9".to_owned(),
            caller_user_id: "u-real-caller".to_owned(),
            caller_device_id: "dev-caller".to_owned(),
            media_kind: proto::CallMediaKind::Audio as i32,
            sdp_offer: "v=0-real-sdp-offer".to_owned(),
            created_at_ms: now_ms,
        }),
        now_ms + 500,
    )
    .await;
    let (ws_ev, ws_payload) = next_call_event(&mut rx, "call-push-ws").await;

    // Assert
    assert!(handled);
    assert_eq!(
        (push_ev.as_str(), ws_ev.as_str()),
        ("INCOMING_INVITE", "INCOMING_INVITE")
    );
    assert_eq!(
        rt.call_state().remote_user_id().as_deref(),
        Some("u-real-caller")
    );
    assert!(ws_payload.contains("v=0-real-sdp-offer"));
    assert!(ws_payload.contains("u-real-caller"));
    shutdown_core_sdk().await.expect("shutdown");
}

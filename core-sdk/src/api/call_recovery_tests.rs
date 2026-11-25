//! Unit tests for Wave 5 Track C `core-sdk` active call recovery, `PEER_RECONNECTING`,
//! `ACTIVE_SFU_ROOM_AVAILABLE` (no auto-join), and 2-way `CallIceRestart` -> `MEDIA_CONNECTED`.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::Value;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::call_fsm::{CallCommand, CallState};
use crate::secrets::SecretString;
use crate::transport::ws_client::{decode_envelope_async, encode_envelope_async};
use crate::transport::{ActiveCallsResponse, ActiveP2pCallResponse, ActiveSfuRoomResponse};

use super::call_events::handle_call_server_payload;
use super::call_recovery::{apply_active_calls_response, sync_active_calls_after_ws_connect};
use super::calls::call_send_ice_restart;
use super::dto::{ClientPlatform, ConnectionStateDto, CoreEvent, CoreInitConfig};
use super::runtime::{CoreRuntime, get_runtime, subscribe_event_bus};
use super::system::{init_core_sdk, set_mobile_secret_tokens, shutdown_core_sdk};
use super::tests::runtime_test_lock;

fn make_cfg(dir: &TempDir, http_base: &str, ws_url: &str) -> CoreInitConfig {
    CoreInitConfig {
        db_dir_path: dir.path().join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: dir.path().join("media").to_string_lossy().into_owned(),
        server_base_url: http_base.to_owned(),
        ws_url: ws_url.to_owned(),
        platform: ClientPlatform::Android,
        app_version: "0.5.0".to_owned(),
        device_name: "w5-recovery-test".to_owned(),
        mobile_db_key_hex: None,
    }
}

async fn init_recovery_runtime(dir: &TempDir, http_base: &str, ws_url: &str) -> Arc<CoreRuntime> {
    init_core_sdk(make_cfg(dir, http_base, ws_url))
        .await
        .expect("init");
    let rt = get_runtime().expect("runtime");
    rt.persist_session_identity("u-alice", "dev-alice")
        .await
        .expect("persist");
    set_mobile_secret_tokens(Some("rt-w5".to_owned())).expect("hydrate");
    rt.http().set_session_credentials(
        Some(SecretString::new("jwt-w5")),
        Some("dev-alice".to_owned()),
    );
    rt
}

async fn next_signal_event(
    rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>,
    expected_type: &str,
) -> (String, Value) {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(CoreEvent::CallSignalReceived { event }) = rx.recv().await
                && event.event_type == expected_type
            {
                let payload: Value = serde_json::from_str(&event.payload_json).expect("json");
                return (event.call_id, payload);
            }
        }
    })
    .await
    .expect("timed out waiting for CallSignalReceived")
}

async fn serve_single_http_json(listener: TcpListener, body: String) {
    let (mut stream, _) = listener.accept().await.expect("http accept");
    let mut buf = [0_u8; 2048];
    let n = stream.read(&mut buf).await.expect("read req");
    let req_str = String::from_utf8_lossy(&buf[..n]);
    assert!(req_str.starts_with("GET /api/v1/calls/active HTTP/"));
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(resp.as_bytes()).await.expect("write resp");
    let _ = stream.shutdown().await;
}

fn mock_active_calls_json() -> String {
    serde_json::json!({
        "server_time_ms": 1_760_000_020_000_i64,
        "active_p2p_call": {
            "call_id": "call-w5-1",
            "conversation_id": "conv-1",
            "peer_user_id": "u-bob",
            "peer_display_name": "Bob",
            "media_kind": "VIDEO",
            "role": "CALLER",
            "phase": "RECONNECTING",
            "started_at_ms": 1_760_000_000_000_i64,
            "answered_at_ms": 1_760_000_002_000_i64,
            "grace_remaining_secs": 15
        },
        "active_sfu_rooms": [{
            "room_id": "sfu-room-9",
            "conversation_id": "conv-9",
            "room_title": "Weekly Sync",
            "participant_count": 3,
            "sframe_required": true
        }]
    })
    .to_string()
}

fn sample_p2p_resp(call_id: &str, role: &str, phase: &str, grace: u32) -> ActiveP2pCallResponse {
    ActiveP2pCallResponse {
        call_id: call_id.to_owned(),
        conversation_id: "conv-1".to_owned(),
        peer_user_id: "u-bob".to_owned(),
        peer_display_name: "Bob".to_owned(),
        media_kind: "VIDEO".to_owned(),
        role: role.to_owned(),
        phase: phase.to_owned(),
        started_at_ms: 1_760_000_000_000,
        answered_at_ms: 1_760_000_002_000,
        grace_remaining_secs: grace,
    }
}

async fn run_ice_restart_answer_ws_server(listener: TcpListener, target_call_id: String) {
    let (tcp, _) = listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    let hello_raw = loop {
        if let WsMessage::Binary(b) = ws.next().await.unwrap().unwrap() {
            break b;
        }
    };
    let hello = decode_envelope_async(hello_raw).await.unwrap();
    let sh = encode_envelope_async(
        hello.correlation_id,
        Utc::now().timestamp_millis(),
        proto::WirePayload {
            body: Some(wire_payload::Body::ServerHello(proto::ServerHello {
                negotiated_version: 1,
                server_time_ms: Utc::now().timestamp_millis(),
                heartbeat_interval_secs: 45,
                max_text_bytes: 16_384,
                max_ws_frame_bytes: 262_144,
                server_ttl_days: 14,
            })),
        },
        false,
    )
    .await
    .unwrap();
    ws.send(WsMessage::Binary(sh)).await.unwrap();
    while let Some(Ok(WsMessage::Binary(b))) = ws.next().await {
        let dec = decode_envelope_async(b).await.unwrap();
        if matches!(
            dec.payload.body,
            Some(wire_payload::Body::CallIceRestart(ref m))
                if m.call_id == target_call_id && m.is_answer
        ) {
            break;
        }
    }
}

async fn wait_for_ws_connected(rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>) {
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
}

#[tokio::test]
async fn sync_active_calls_emits_recovery_ws_reconnected_sfu_banner_and_two_way_ice_restart() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http");
    let http_addr = http_listener.local_addr().expect("http addr");
    let http_srv = tokio::spawn(serve_single_http_json(
        http_listener,
        mock_active_calls_json(),
    ));
    let dir = TempDir::new().expect("tempdir");
    let rt = init_recovery_runtime(
        &dir,
        &format!("http://{http_addr}"),
        "ws://127.0.0.1:9/v1/ws",
    )
    .await;
    let mut rx = subscribe_event_bus();

    // Act 1: Cold-start sync -> ACTIVE_CALL_RECOVERY + ACTIVE_SFU_ROOM_AVAILABLE (no SFU auto-join)
    sync_active_calls_after_ws_connect(&rt).await;
    http_srv.await.expect("http server");
    let (rec_id, rec_payload) = next_signal_event(&mut rx, "ACTIVE_CALL_RECOVERY").await;
    let (sfu_id, sfu_payload) = next_signal_event(&mut rx, "ACTIVE_SFU_ROOM_AVAILABLE").await;
    assert_eq!(
        (
            rec_id.as_str(),
            rec_payload["grace_remaining_secs"].as_u64()
        ),
        ("call-w5-1", Some(15))
    );
    assert_eq!(
        (
            sfu_id.as_str(),
            sfu_payload["rooms"].as_array().unwrap().len()
        ),
        ("sfu-room-9", 1)
    );
    assert!(!rt.call_state().sfu().has_open_room());

    // Act 2: Second sync while FSM live -> WS_RECONNECTED_DURING_CALL + empty SFU dismiss
    let second = ActiveCallsResponse {
        server_time_ms: 1_760_000_022_000,
        active_p2p_call: Some(sample_p2p_resp("call-w5-1", "CALLER", "RECONNECTING", 13)),
        active_sfu_rooms: Vec::new(),
    };
    apply_active_calls_response(&rt, second, 1_760_000_022_000).await;
    let (reconn_id, _) = next_signal_event(&mut rx, "WS_RECONNECTED_DURING_CALL").await;
    let (clear_id, clear_payload) = next_signal_event(&mut rx, "ACTIVE_SFU_ROOM_AVAILABLE").await;
    assert_eq!((reconn_id.as_str(), clear_id.as_str()), ("call-w5-1", ""));
    assert!(clear_payload["rooms"].as_array().unwrap().is_empty());

    // Act 3: Inbound CallIceRestart(is_answer=true) -> Active + ICE_RESTART + MEDIA_CONNECTED
    let ice_ans = wire_payload::Body::CallIceRestart(proto::CallIceRestart {
        call_id: "call-w5-1".to_owned(),
        sdp_offer: "v=0-ice-answer".to_owned(),
        is_answer: true,
    });
    assert!(handle_call_server_payload(&rt, ice_ans, 1_760_000_023_000).await);
    let (ice_id, _) = next_signal_event(&mut rx, "ICE_RESTART").await;
    let (conn_id, _) = next_signal_event(&mut rx, "MEDIA_CONNECTED").await;

    // Assert
    assert_eq!(
        (ice_id.as_str(), conn_id.as_str()),
        ("call-w5-1", "call-w5-1")
    );
    assert_eq!(rt.call_state().current_state(), CallState::Active);
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn peer_reconnecting_and_send_ice_restart_answer_transition_back_to_active() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let srv = tokio::spawn(run_ice_restart_answer_ws_server(
        ws_listener,
        "call-peer-b".to_owned(),
    ));
    let dir = TempDir::new().expect("tempdir");
    let mut rx = subscribe_event_bus();
    let rt =
        init_recovery_runtime(&dir, "http://127.0.0.1:9", &format!("ws://{ws_addr}/v1/ws")).await;
    rt.spawn_connect_ws_if_ready();
    wait_for_ws_connected(&mut rx).await;

    let seed = ActiveCallsResponse {
        server_time_ms: 100,
        active_p2p_call: Some(sample_p2p_resp("call-peer-b", "CALLEE", "ACTIVE", 0)),
        active_sfu_rooms: vec![ActiveSfuRoomResponse {
            room_id: "sfu-zero".to_owned(),
            conversation_id: "conv-z".to_owned(),
            room_title: "Empty".to_owned(),
            participant_count: 0,
            sframe_required: false,
        }],
    };
    apply_active_calls_response(&rt, seed, 100).await;
    let _ = rt.call_state().handle_command(CallCommand::MediaConnected {
        call_id: "call-peer-b".to_owned(),
        now_ms: 110,
    });
    assert_eq!(rt.call_state().current_state(), CallState::Active);

    // Act 1: Receive CallPeerReconnecting -> Reconnecting + PEER_RECONNECTING
    let peer_recon = wire_payload::Body::CallPeerReconnecting(proto::CallPeerReconnecting {
        call_id: "call-peer-b".to_owned(),
        disconnected_user_id: "u-a".to_owned(),
        grace_timeout_secs: 20,
    });
    assert!(handle_call_server_payload(&rt, peer_recon, 200).await);
    let (pr_id, pr_payload) = next_signal_event(&mut rx, "PEER_RECONNECTING").await;
    assert_eq!(
        (pr_id.as_str(), pr_payload["grace_timeout_secs"].as_u64()),
        ("call-peer-b", Some(20))
    );
    assert_eq!(rt.call_state().current_state(), CallState::Reconnecting);

    // Act 2: Peer B sends CallIceRestart(is_answer=true) -> Active + MEDIA_CONNECTED (LOW-W5-01)
    call_send_ice_restart("call-peer-b".to_owned(), "v=0-ice-ans".to_owned(), true)
        .await
        .expect("send ice restart answer");
    let (mc_id, _) = next_signal_event(&mut rx, "MEDIA_CONNECTED").await;
    srv.await.expect("ws server");

    // Assert
    assert_eq!(mc_id, "call-peer-b");
    assert_eq!(rt.call_state().current_state(), CallState::Active);
    shutdown_core_sdk().await.expect("shutdown");
}

//! Unit tests for `ws_client/` binary framing, `zstd` zip-bomb defense, handshake, and events.

use std::time::Duration;

use bytes::Bytes;
use chat_proto::v1 as proto;
use chat_proto::v1::{wire_envelope, wire_payload};
use futures_util::{SinkExt as _, StreamExt as _};
use prost::Message as _;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::secrets::SecretString;
use crate::transport::CoreErrorCode;

use super::adaptive_heartbeat::{
    AdaptiveHeartbeatConfig, AdaptiveHeartbeatEngine, AdaptiveHeartbeatTracker, HeartbeatAction,
    WsLifecycleState, compute_step_down_interval,
};
use super::handshake::normalize_heartbeat_interval;
use super::io_loop::{WsIoLoopCtx, run_ws_io_loop};
use super::{
    CURRENT_PROTOCOL_VERSION, MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES, WsClientConfig,
    WsClientHandle, WsPushEvent, WsTransport as _, ZSTD_COMPRESSION_LEVEL, decode_envelope,
    decode_envelope_async, encode_envelope, encode_envelope_async,
};

fn make_text_payload(len: usize) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest {
                conversation_id: "conv-1".to_owned(),
                client_msg_id: "cli-1".to_owned(),
                msg_type: proto::MessageType::Text as i32,
                body_text: "x".repeat(len),
                ..proto::SendMessageRequest::default()
            },
        )),
    }
}

fn expect_binary_frame(msg: WsMessage) -> Bytes {
    let maybe_bin = match msg {
        WsMessage::Binary(raw) => Some(raw),
        _ => None,
    };
    maybe_bin.expect("expected binary WebSocket frame")
}

async fn recv_decoded_frame<S>(ws: &mut S) -> super::DecodedEnvelope
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let raw = expect_binary_frame(ws.next().await.expect("frame").expect("ws ok"));
    decode_envelope_async(raw).await.expect("decode frame")
}

async fn send_mock_frame<S>(ws: &mut S, corr_id: u64, ts_ms: i64, body: wire_payload::Body)
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let wire = encode_envelope_async(
        corr_id,
        ts_ms,
        proto::WirePayload { body: Some(body) },
        true,
    )
    .await
    .expect("encode mock frame");
    ws.send(WsMessage::Binary(wire))
        .await
        .expect("send mock frame");
}

async fn mock_handshake<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let decoded = recv_decoded_frame(ws).await;
    assert!(matches!(
        decoded.payload.body,
        Some(wire_payload::Body::ClientHello(ref h))
            if h.protocol_version == CURRENT_PROTOCOL_VERSION
                && h.access_token == "jwt-secret-123"
                && h.supports_zstd
    ));
    send_mock_frame(
        ws,
        decoded.correlation_id,
        1_700_000_000_000,
        wire_payload::Body::ServerHello(proto::ServerHello {
            negotiated_version: CURRENT_PROTOCOL_VERSION,
            server_time_ms: 1_700_000_000_000,
            heartbeat_interval_secs: 45,
            max_text_bytes: 16_384,
            max_ws_frame_bytes: 262_144,
            server_ttl_days: 14,
        }),
    )
    .await;
}

async fn mock_ping_and_error<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let ping_dec = recv_decoded_frame(ws).await;
    let maybe_seq = match ping_dec.payload.body {
        Some(wire_payload::Body::Ping(p)) => Some(p.seq),
        _ => None,
    };
    let ping_seq = maybe_seq.expect("expected Ping payload");
    send_mock_frame(
        ws,
        ping_dec.correlation_id,
        1_700_000_000_100,
        wire_payload::Body::Pong(proto::Pong {
            seq: ping_seq,
            server_time_ms: 1_700_000_000_100,
        }),
    )
    .await;

    let req_dec = recv_decoded_frame(ws).await;
    send_mock_frame(
        ws,
        req_dec.correlation_id,
        1_700_000_000_200,
        wire_payload::Body::ErrorFrame(proto::ErrorFrame {
            code: proto::ErrorCode::Forbidden as i32,
            message: "blocked".to_owned(),
            retry_after_ms: 0,
            is_retryable: false,
        }),
    )
    .await;
}

async fn run_mock_ws_server(listener: TcpListener) {
    let (tcp, _) = listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp)
        .await
        .expect("accept ws");

    mock_handshake(&mut ws).await;
    mock_ping_and_error(&mut ws).await;

    send_mock_frame(
        &mut ws,
        0,
        1_700_000_000_300,
        wire_payload::Body::ServerDraining(proto::ServerDraining {
            reconnect_jitter_min_ms: 1_000,
            reconnect_jitter_max_ms: 5_000,
            shutdown_deadline_ms: 25_000,
            reason: "deploy".to_owned(),
        }),
    )
    .await;
    send_mock_frame(
        &mut ws,
        0,
        1_700_000_000_400,
        wire_payload::Body::ForceLogout(proto::ForceLogout {
            code: proto::ErrorCode::SessionRevoked as i32,
            revoked_session_ver: 2,
            reason: "device revoked".to_owned(),
        }),
    )
    .await;
}

#[test]
fn codec_compresses_at_1024_bytes_and_rejects_oversized_and_zip_bomb_frames() {
    // Arrange
    let small = make_text_payload(64);
    let large = make_text_payload(4_096);
    let oversized_raw = vec![0_u8; MAX_WS_FRAME_BYTES + 1];
    let zip_bomb_plain = vec![0_u8; MAX_DECOMPRESSED_BYTES + 4_096];
    let zip_bomb_compressed =
        zstd::bulk::compress(&zip_bomb_plain, ZSTD_COMPRESSION_LEVEL).expect("compress bomb");
    assert!(zip_bomb_compressed.len() < MAX_WS_FRAME_BYTES);
    let zip_bomb_wire = proto::WireEnvelope {
        correlation_id: 9,
        sent_at_ms: 1_700_000_000_000,
        transport: Some(wire_envelope::Transport::ZstdPayload(zip_bomb_compressed)),
    }
    .encode_to_vec();

    // Act
    let small_wire = encode_envelope(1, 100, small.clone(), true).expect("encode small");
    let large_wire = encode_envelope(2, 200, large.clone(), true).expect("encode large");
    let small_dec = decode_envelope(&small_wire).expect("decode small");
    let large_dec = decode_envelope(&large_wire).expect("decode large");
    let oversized_err = decode_envelope(&oversized_raw).expect_err("reject > 256 KiB");
    let bomb_err = decode_envelope(&zip_bomb_wire).expect_err("reject > 1 MiB zip bomb");

    // Assert
    assert!(!small_dec.was_compressed);
    assert_eq!(small_dec.payload, small);
    assert!(large_dec.was_compressed);
    assert!(large_wire.len() < 512);
    assert_eq!(large_dec.payload, large);
    assert_eq!(oversized_err.code(), CoreErrorCode::PayloadTooLarge);
    assert_eq!(bomb_err.code(), CoreErrorCode::PayloadTooLarge);
}

#[tokio::test]
async fn async_decode_rejects_zip_bomb_above_1mib() {
    // Arrange
    let bomb_plain = vec![b'B'; MAX_DECOMPRESSED_BYTES + 1];
    let bomb_zstd = zstd::bulk::compress(&bomb_plain, ZSTD_COMPRESSION_LEVEL).expect("compress");
    let bomb_wire = Bytes::from(
        proto::WireEnvelope {
            correlation_id: 5,
            sent_at_ms: 1,
            transport: Some(wire_envelope::Transport::ZstdPayload(bomb_zstd)),
        }
        .encode_to_vec(),
    );

    // Act
    let err = decode_envelope_async(bomb_wire)
        .await
        .expect_err("async zip bomb rejected");

    // Assert
    assert_eq!(err.code(), CoreErrorCode::PayloadTooLarge);
}

#[tokio::test]
async fn ws_client_completes_handshake_pairs_correlation_handles_ping_draining_and_force_logout() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let server_task = tokio::spawn(run_mock_ws_server(listener));
    let cfg = WsClientConfig::new(
        format!("ws://{addr}/v1/ws"),
        SecretString::new("jwt-secret-123"),
        "dev-uuid-1",
        proto::Platform::Windows,
        "0.1.0",
    );

    // Act
    let (client, mut push_rx) = WsClientHandle::connect(cfg).await.expect("ws connect");
    let pong = client.send_ping(77).await.expect("pong");
    let forbidden_err = client
        .send_request(make_text_payload(32))
        .await
        .expect_err("must receive mapped FORBIDDEN ErrorFrame");
    let ev_drain = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
        .await
        .expect("drain timeout")
        .expect("drain event");
    let ev_logout = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
        .await
        .expect("logout timeout")
        .expect("logout event");
    server_task.await.expect("server task");

    // Assert
    assert_eq!(client.server_hello().negotiated_version, 1);
    assert_eq!(client.server_hello().heartbeat_interval_secs, 45);
    assert_eq!(pong.seq, 77);
    assert_eq!(forbidden_err.code(), CoreErrorCode::Forbidden);
    assert!(!forbidden_err.is_retryable());
    assert!(matches!(
        ev_drain,
        WsPushEvent::ServerDraining {
            reconnect_delay_ms,
            shutdown_deadline_ms: 25_000,
            ..
        } if (1_000..=5_000).contains(&reconnect_delay_ms)
    ));
    assert!(matches!(
        ev_logout,
        WsPushEvent::ForceLogout {
            code: CoreErrorCode::SessionRevoked,
            revoked_session_ver: 2,
            ..
        }
    ));
}

#[test]
fn normalize_heartbeat_interval_clamps_to_safe_bounds() {
    // Arrange & Act & Assert
    assert_eq!(normalize_heartbeat_interval(0), Duration::from_secs(45));
    assert_eq!(normalize_heartbeat_interval(3), Duration::from_secs(10));
    assert_eq!(normalize_heartbeat_interval(10), Duration::from_secs(10));
    assert_eq!(normalize_heartbeat_interval(45), Duration::from_secs(45));
    assert_eq!(normalize_heartbeat_interval(120), Duration::from_secs(120));
    assert_eq!(normalize_heartbeat_interval(999), Duration::from_secs(120));
}

#[tokio::test]
async fn ws_io_loop_sends_keepalive_pings_and_closes_on_heartbeat_timeout() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
    let server_task = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.expect("accept");
        let mut ws = tokio_tungstenite::accept_async(tcp)
            .await
            .expect("accept ws");
        // Receive the first client keepalive Ping and reply Pong, then stop polling `ws`
        // so tungstenite does not auto-reply to subsequent Pings (simulating half-open peer).
        let mut saw_ping = false;
        while let Some(Ok(frame)) = ws.next().await {
            if let WsMessage::Ping(data) = frame {
                saw_ping = true;
                ws.send(WsMessage::Pong(data)).await.expect("send pong");
                break;
            }
        }
        let _ = done_rx.await;
        saw_ping
    });

    let (client_stream, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
        .await
        .expect("connect");
    let (out_tx, out_rx) = tokio::sync::mpsc::channel(8);
    let (push_tx, mut push_rx) = tokio::sync::mpsc::channel(8);
    let hb_cfg = AdaptiveHeartbeatConfig::with_custom_durations(
        Duration::from_millis(50),
        Duration::from_millis(20),
        Duration::from_millis(80),
        Duration::from_secs(20),
    );
    let hb_tracker = std::sync::Arc::new(AdaptiveHeartbeatTracker::new(
        hb_cfg.foreground_interval,
        hb_cfg.min_step_down_interval,
    ));
    let ctx = WsIoLoopCtx {
        self_outbound_tx: out_tx.clone(),
        push_tx,
        pending: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        supports_zstd: true,
        heartbeat_config: hb_cfg,
        heartbeat_tracker: std::sync::Arc::clone(&hb_tracker),
    };

    // Act
    let loop_task = tokio::spawn(run_ws_io_loop(client_stream, out_rx, ctx));
    let ev = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
        .await
        .expect("timeout waiting for heartbeat disconnect")
        .expect("disconnect event");
    let _ = done_tx.send(());
    loop_task.await.expect("loop task");
    let saw_ping = server_task.await.expect("server task");
    drop(out_tx);

    // Assert
    assert!(saw_ping, "expected client to emit periodic WsMessage::Ping");
    assert!(matches!(
        ev,
        WsPushEvent::Disconnected { ref reason } if reason == "heartbeat timeout"
    ));
    assert_eq!(hb_tracker.step_down_count(), 1);
    assert!(hb_tracker.current_interval() < Duration::from_millis(50));
}

#[test]
fn adaptive_heartbeat_engine_piggybacks_and_detects_5s_early_nat_cut() {
    // Arrange
    let cfg = AdaptiveHeartbeatConfig::from_server_hello_secs(45);
    let mut engine = AdaptiveHeartbeatEngine::new(cfg.foreground_interval, cfg, 0);

    // Act & Assert: Ping piggybacking resets timer on outbound + inbound data
    engine.on_data_sent(30_000);
    assert_eq!(
        engine.poll(45_000),
        HeartbeatAction::WaitUntil {
            deadline_ms: 75_000
        }
    );
    engine.on_data_received(60_000);
    assert_eq!(
        engine.poll(104_999),
        HeartbeatAction::WaitUntil {
            deadline_ms: 105_000
        }
    );

    // Idle until t=105s -> Ping(1), then 5s pong timeout at t=110s -> step-down 45s -> 30s
    assert_eq!(engine.poll(105_000), HeartbeatAction::SendPing { seq: 1 });
    assert_eq!(
        engine.poll(109_999),
        HeartbeatAction::WaitUntil {
            deadline_ms: 110_000
        }
    );
    assert_eq!(
        engine.poll(110_000),
        HeartbeatAction::EarlyNatCutTimeout {
            next_interval: Duration::from_secs(30)
        }
    );
}

#[test]
fn adaptive_heartbeat_tracker_steps_down_ladder_and_resets_on_network_change() {
    // Arrange
    let tracker = AdaptiveHeartbeatTracker::new(Duration::from_secs(45), Duration::from_secs(15));

    // Act & Assert: 45s -> 30s -> 20s -> 15s (floor 15s), then reset on network switch
    assert_eq!(tracker.record_early_nat_cut(), Duration::from_secs(30));
    assert_eq!(tracker.record_early_nat_cut(), Duration::from_secs(20));
    assert_eq!(tracker.record_early_nat_cut(), Duration::from_secs(15));
    assert_eq!(tracker.record_early_nat_cut(), Duration::from_secs(15));
    assert_eq!(tracker.step_down_count(), 4);
    assert_eq!(tracker.on_network_changed(), Duration::from_secs(45));
    assert_eq!(tracker.step_down_count(), 0);
    assert_eq!(
        compute_step_down_interval(Duration::from_secs(60), Duration::from_secs(15)),
        Duration::from_secs(45)
    );
}

#[test]
fn adaptive_heartbeat_engine_background_shutdown_respects_active_call_guard() {
    // Arrange
    let cfg = AdaptiveHeartbeatConfig::default();
    let mut engine = AdaptiveHeartbeatEngine::new(cfg.foreground_interval, cfg, 0);

    // Act 1: Background WITH active call -> stays alive
    engine.set_lifecycle(WsLifecycleState::Background, true, 1_000);
    assert!(matches!(
        engine.poll(25_000),
        HeartbeatAction::WaitUntil { .. }
    ));

    // Act 2: Call ends in Background -> shuts down cleanly after 20s grace
    engine.set_lifecycle(WsLifecycleState::Background, false, 25_000);
    assert_eq!(
        engine.poll(44_999),
        HeartbeatAction::WaitUntil {
            deadline_ms: 45_000
        }
    );
    assert_eq!(engine.poll(45_000), HeartbeatAction::ShutdownBackground);
}

async fn run_ping_counting_ws_server(listener: TcpListener) -> (usize, bool) {
    let (tcp, _) = listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp)
        .await
        .expect("accept ws");
    mock_handshake(&mut ws).await;
    let mut ping_count = 0_usize;
    let mut saw_close = false;
    while let Some(Ok(frame)) = ws.next().await {
        match frame {
            WsMessage::Ping(d) => {
                ping_count += 1;
                let _ = ws.send(WsMessage::Pong(d)).await;
            }
            WsMessage::Close(_) => {
                saw_close = true;
                break;
            }
            _ => {}
        }
    }
    (ping_count, saw_close)
}

#[tokio::test]
async fn ws_client_piggybacks_pings_and_shuts_down_zero_timer_in_background() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server_task = tokio::spawn(run_ping_counting_ws_server(listener));
    let mut cfg = WsClientConfig::new(
        format!("ws://{addr}/v1/ws"),
        SecretString::new("jwt-secret-123"),
        "dev-adaptive-1",
        proto::Platform::Android,
        "0.2.0",
    );
    cfg.adaptive_heartbeat = Some(AdaptiveHeartbeatConfig::with_custom_durations(
        Duration::from_millis(120),
        Duration::from_millis(40),
        Duration::from_millis(60),
        Duration::from_millis(80),
    ));

    // Act: active traffic piggybacks pings; Background closes cleanly with 0 timers
    let (client, mut push_rx) = WsClientHandle::connect(cfg).await.expect("connect");
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        client
            .send_fire_and_forget(make_text_payload(8))
            .await
            .expect("send data");
    }
    client
        .set_lifecycle_state(WsLifecycleState::Background, false)
        .await;
    let ev = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
        .await
        .expect("bg shutdown timeout")
        .expect("bg shutdown event");
    let (ping_count, saw_close) = server_task.await.expect("server task");

    // Assert
    assert_eq!(ping_count, 0, "piggybacking must suppress redundant Pings");
    assert!(saw_close, "client must send clean Close on background idle");
    assert!(
        matches!(ev, WsPushEvent::Disconnected { ref reason } if reason == "background idle shutdown")
    );
    assert!(
        client.is_closed(),
        "I/O loop must exit completely (0 active timers)"
    );
}

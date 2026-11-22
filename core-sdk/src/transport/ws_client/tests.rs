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

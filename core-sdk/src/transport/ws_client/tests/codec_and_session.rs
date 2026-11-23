//! Tests for `zstd` framing/zip-bomb protection, handshake, correlation pairing, and draining.

use std::time::Duration;

use bytes::Bytes;
use prost::Message as _;
use tokio::net::TcpListener;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_envelope;

use crate::secrets::SecretString;
use crate::transport::CoreErrorCode;

use super::super::handshake::normalize_heartbeat_interval;
use super::super::{
    MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES, WsClientConfig, WsClientHandle, WsPushEvent,
    WsTransport as _, ZSTD_COMPRESSION_LEVEL, decode_envelope, decode_envelope_async,
    encode_envelope,
};
use super::fixtures::{make_text_payload, run_mock_ws_server};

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

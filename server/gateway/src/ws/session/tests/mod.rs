//! Unit tests for WebSocket session handshake, revocation, heartbeat, force-logout, and zip-bomb guards.

mod fixtures;

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use prost::Message as _;
use uuid::Uuid;

use chat_common::clock::Clock as _;
use chat_common::error::ErrorCode;
use chat_common::security::ACCESS_TOKEN_TTL_SECS;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::codec::{CURRENT_PROTOCOL_VERSION, MAX_DECOMPRESSED_BYTES, ZSTD_COMPRESSION_LEVEL};

use super::{
    AllowAllRevocationChecker, CLIENT_HELLO_TIMEOUT, MokaSessionRevocationCache,
    NoopCommandDispatcher, WS_CLOSE_MESSAGE_TOO_BIG, WS_CLOSE_POLICY_VIOLATION,
    WS_CLOSE_UNSUPPORTED_DATA, WsStreamFrame, serve_websocket_session,
};
use fixtures::{
    EchoDispatcher, assert_client_hello_roundtrip, assert_ping_and_message_echo, build_test_deps,
    extract_binary, make_client_hello_wire, make_duplex_pair, recv_decoded,
};

#[tokio::test]
async fn client_hello_timeout_5s_sends_unauthenticated_error_and_closes() {
    // Arrange: assert default timeout constant is 5s and verify timeout behavior deterministically
    assert_eq!(CLIENT_HELLO_TIMEOUT, Duration::from_secs(5));
    let (mut server_transport, _client_tx, mut client_rx) = make_duplex_pair();
    let (deps, _jwt, _clock) = build_test_deps(
        Arc::new(AllowAllRevocationChecker),
        Arc::new(NoopCommandDispatcher),
        Duration::from_millis(80),
    );

    let server_task = tokio::spawn(async move {
        serve_websocket_session(&mut server_transport, deps).await;
    });

    // Act: client remains silent past the ClientHello deadline
    let first = client_rx.recv().await.expect("must receive ErrorFrame");
    let second = client_rx.recv().await.expect("must receive Close frame");
    server_task.await.expect("session exits cleanly");

    // Assert
    let decoded =
        crate::ws::codec::decode_envelope(&extract_binary(first)).expect("decode ErrorFrame");
    assert!(matches!(
        decoded.payload.body,
        Some(wire_payload::Body::ErrorFrame(ref ef))
            if ef.code == proto::ErrorCode::Unauthenticated as i32
    ));
    assert!(matches!(
        second,
        WsStreamFrame::Close {
            code: WS_CLOSE_POLICY_VIOLATION,
            ..
        }
    ));
}

#[tokio::test]
async fn client_hello_wrong_protocol_version_returns_upgrade_required() {
    // Arrange
    let (mut server_transport, client_tx, mut client_rx) = make_duplex_pair();
    let (deps, jwt, clock) = build_test_deps(
        Arc::new(AllowAllRevocationChecker),
        Arc::new(NoopCommandDispatcher),
        CLIENT_HELLO_TIMEOUT,
    );
    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let token = jwt
        .issue_access_token(
            user_id,
            device_id,
            1,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap();
    let raw = make_client_hello_wire(7, 99, token.expose(), device_id, clock.now_unix_millis());

    let server_task = tokio::spawn(async move {
        serve_websocket_session(&mut server_transport, deps).await;
    });

    // Act
    client_tx.send(WsStreamFrame::Binary(raw)).await.unwrap();
    let first = client_rx.recv().await.expect("ErrorFrame");
    let second = client_rx.recv().await.expect("Close frame");
    server_task.await.unwrap();

    // Assert
    let decoded = crate::ws::codec::decode_envelope(&extract_binary(first)).unwrap();
    assert_eq!(decoded.correlation_id, 7);
    assert!(matches!(
        decoded.payload.body,
        Some(wire_payload::Body::ErrorFrame(ref ef))
            if ef.code == proto::ErrorCode::UpgradeRequired as i32
    ));
    assert!(matches!(
        second,
        WsStreamFrame::Close {
            code: WS_CLOSE_POLICY_VIOLATION,
            ..
        }
    ));
}

#[tokio::test]
async fn client_hello_revoked_session_is_rejected_immediately() {
    // Arrange
    let revocation = Arc::new(MokaSessionRevocationCache::default());
    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    revocation.mark_revoked(device_id, 4);

    let (mut server_transport, client_tx, mut client_rx) = make_duplex_pair();
    let (deps, jwt, clock) = build_test_deps(
        revocation,
        Arc::new(NoopCommandDispatcher),
        CLIENT_HELLO_TIMEOUT,
    );
    let token = jwt
        .issue_access_token(
            user_id,
            device_id,
            4,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap();
    let raw = make_client_hello_wire(
        8,
        CURRENT_PROTOCOL_VERSION,
        token.expose(),
        device_id,
        clock.now_unix_millis(),
    );

    let server_task = tokio::spawn(async move {
        serve_websocket_session(&mut server_transport, deps).await;
    });

    // Act
    client_tx.send(WsStreamFrame::Binary(raw)).await.unwrap();
    let first = client_rx.recv().await.expect("ErrorFrame");
    server_task.await.unwrap();

    // Assert
    let decoded = crate::ws::codec::decode_envelope(&extract_binary(first)).unwrap();
    assert!(matches!(
        decoded.payload.body,
        Some(wire_payload::Body::ErrorFrame(ref ef))
            if ef.code == proto::ErrorCode::SessionRevoked as i32
    ));
}

#[tokio::test]
async fn authenticated_session_handles_hello_ping_dispatch_and_force_logout() {
    // Arrange
    let (mut server_transport, client_tx, mut client_rx) = make_duplex_pair();
    let (deps, jwt, clock) = build_test_deps(
        Arc::new(AllowAllRevocationChecker),
        Arc::new(EchoDispatcher),
        CLIENT_HELLO_TIMEOUT,
    );
    let hub = Arc::clone(&deps.hub);
    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let token = jwt
        .issue_access_token(
            user_id,
            device_id,
            1,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap();
    let server_task = tokio::spawn(async move {
        serve_websocket_session(&mut server_transport, deps).await;
    });

    // Act: Handshake, Ping/Pong, SendMessage echo, and ForceLogout
    let now_ms = clock.now_unix_millis();
    assert_client_hello_roundtrip(
        &client_tx,
        &mut client_rx,
        token.expose(),
        device_id,
        now_ms,
    )
    .await;
    assert_ping_and_message_echo(&client_tx, &mut client_rx, now_ms).await;

    let logged_out = hub.force_logout(
        user_id,
        Some(device_id),
        ErrorCode::SessionRevoked,
        1,
        "USER_LOGOUT",
    );
    let fl = recv_decoded(&mut client_rx).await;
    let close_frame = client_rx.recv().await.unwrap();
    server_task.await.unwrap();

    // Assert
    assert_eq!(logged_out, 1);
    assert!(matches!(
        fl.payload.body,
        Some(wire_payload::Body::ForceLogout(ref f)) if f.reason == "USER_LOGOUT"
    ));
    assert!(matches!(
        close_frame,
        WsStreamFrame::Close {
            code: WS_CLOSE_POLICY_VIOLATION,
            ..
        }
    ));
    assert_eq!(hub.active_connections(), 0);
    assert_eq!(hub.global_buffer().current_bytes(), 0);
}

#[tokio::test]
async fn text_frame_during_handshake_closes_with_unsupported_data() {
    // Arrange
    let (mut server_transport, client_tx, mut client_rx) = make_duplex_pair();
    let (deps, _, _) = build_test_deps(
        Arc::new(AllowAllRevocationChecker),
        Arc::new(NoopCommandDispatcher),
        CLIENT_HELLO_TIMEOUT,
    );
    let server_task = tokio::spawn(async move {
        serve_websocket_session(&mut server_transport, deps).await;
    });

    // Act
    client_tx.send(WsStreamFrame::Text).await.unwrap();
    let close = client_rx.recv().await.unwrap();
    server_task.await.unwrap();

    // Assert
    assert!(matches!(
        close,
        WsStreamFrame::Close {
            code: WS_CLOSE_UNSUPPORTED_DATA,
            ..
        }
    ));
}

#[tokio::test]
async fn zip_bomb_during_handshake_returns_payload_too_large_and_1009() {
    // Arrange
    let (mut server_transport, client_tx, mut client_rx) = make_duplex_pair();
    let (deps, _, _) = build_test_deps(
        Arc::new(AllowAllRevocationChecker),
        Arc::new(NoopCommandDispatcher),
        CLIENT_HELLO_TIMEOUT,
    );
    let server_task = tokio::spawn(async move {
        serve_websocket_session(&mut server_transport, deps).await;
    });
    let bomb_zstd = zstd::bulk::compress(
        &vec![0_u8; MAX_DECOMPRESSED_BYTES + 4096],
        ZSTD_COMPRESSION_LEVEL,
    )
    .unwrap();
    let bomb_env = Bytes::from(
        proto::WireEnvelope {
            correlation_id: 5,
            sent_at_ms: 0,
            transport: Some(proto::wire_envelope::Transport::ZstdPayload(bomb_zstd)),
        }
        .encode_to_vec(),
    );

    // Act
    client_tx
        .send(WsStreamFrame::Binary(bomb_env))
        .await
        .unwrap();
    let err_env = recv_decoded(&mut client_rx).await;
    let close = client_rx.recv().await.unwrap();
    server_task.await.unwrap();

    // Assert
    assert!(matches!(
        err_env.payload.body,
        Some(wire_payload::Body::ErrorFrame(ref ef))
            if ef.code == proto::ErrorCode::PayloadTooLarge as i32
    ));
    assert!(matches!(
        close,
        WsStreamFrame::Close {
            code: WS_CLOSE_MESSAGE_TOO_BIG,
            ..
        }
    ));
}

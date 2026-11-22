use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{TimeZone, Utc};
use prost::Message as _;
use tokio::sync::mpsc;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::error::{AppError, ErrorCode};
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use super::{
    AllowAllRevocationChecker, AuthenticatedSession, CLIENT_HELLO_TIMEOUT,
    MokaSessionRevocationCache, NoopCommandDispatcher, SessionRevocationChecker,
    WS_CLOSE_MESSAGE_TOO_BIG, WS_CLOSE_POLICY_VIOLATION, WS_CLOSE_UNSUPPORTED_DATA,
    WsCommandDispatcher, WsFrameTransport, WsSessionDeps, WsStreamFrame, serve_websocket_session,
};
use crate::ws::codec::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, MAX_DECOMPRESSED_BYTES, ZSTD_COMPRESSION_LEVEL,
};
use crate::ws::hub::WsHub;

struct DuplexTransport {
    rx: mpsc::Receiver<WsStreamFrame>,
    tx: mpsc::Sender<WsStreamFrame>,
}

#[async_trait]
impl WsFrameTransport for DuplexTransport {
    async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>> {
        self.rx.recv().await.map(Ok)
    }

    async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String> {
        self.tx.send(frame).await.map_err(|err| err.to_string())
    }
}

fn make_duplex_pair() -> (
    DuplexTransport,
    mpsc::Sender<WsStreamFrame>,
    mpsc::Receiver<WsStreamFrame>,
) {
    let (c2s_tx, c2s_rx) = mpsc::channel(32);
    let (s2c_tx, s2c_rx) = mpsc::channel(32);
    (
        DuplexTransport {
            rx: c2s_rx,
            tx: s2c_tx,
        },
        c2s_tx,
        s2c_rx,
    )
}

#[derive(Debug)]
struct EchoDispatcher;

#[async_trait]
impl WsCommandDispatcher for EchoDispatcher {
    async fn dispatch(
        &self,
        _session: &AuthenticatedSession,
        _correlation_id: u64,
        payload: proto::WirePayload,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        if let Some(wire_payload::Body::SendMessageRequest(req)) = payload.body {
            return Ok(Some(proto::WirePayload {
                body: Some(wire_payload::Body::SendMessageAck(proto::SendMessageAck {
                    conversation_id: req.conversation_id,
                    client_msg_id: req.client_msg_id,
                    server_msg_id: "srv-1".to_owned(),
                    timeline_epoch: 1,
                    seq_id: 1,
                    created_at_ms: 1_763_769_600_000,
                    is_duplicate: false,
                })),
            }));
        }
        Ok(None)
    }
}

fn build_test_deps(
    revocation: Arc<dyn SessionRevocationChecker>,
    dispatcher: Arc<dyn WsCommandDispatcher>,
    handshake_timeout: Duration,
) -> (Arc<WsSessionDeps>, Arc<Ed25519JwtCodec>, Arc<FixedClock>) {
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let clock = Arc::new(FixedClock::new(start));
    let jwt_codec = Arc::new(Ed25519JwtCodec::from_seed(
        [42_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let hub = Arc::new(WsHub::new(
        None,
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    ));
    let mut deps = WsSessionDeps::new(
        hub,
        Arc::clone(&jwt_codec),
        revocation,
        dispatcher,
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        None,
    );
    deps.handshake_timeout = handshake_timeout;
    (Arc::new(deps), jwt_codec, clock)
}

fn extract_binary(frame: WsStreamFrame) -> Bytes {
    let maybe_bytes = match frame {
        WsStreamFrame::Binary(bytes) => Some(bytes),
        _ => None,
    };
    maybe_bytes.expect("expected binary WebSocket frame")
}

fn make_client_hello_wire(
    correlation_id: u64,
    protocol_version: u32,
    token: &str,
    device_id: Uuid,
    now_ms: i64,
) -> Bytes {
    let hello = proto::WirePayload {
        body: Some(wire_payload::Body::ClientHello(proto::ClientHello {
            protocol_version,
            access_token: token.to_owned(),
            device_id: device_id.to_string(),
            platform: proto::Platform::Linux as i32,
            app_version: "0.1.0".to_owned(),
            supports_zstd: true,
            capabilities: vec![],
        })),
    };
    crate::ws::codec::encode_envelope(correlation_id, now_ms, hello, false).unwrap()
}

async fn recv_decoded(client_rx: &mut mpsc::Receiver<WsStreamFrame>) -> DecodedEnvelope {
    let frame = client_rx.recv().await.expect("must receive binary frame");
    crate::ws::codec::decode_envelope(&extract_binary(frame)).expect("decode envelope")
}

async fn assert_client_hello_roundtrip(
    client_tx: &mpsc::Sender<WsStreamFrame>,
    client_rx: &mut mpsc::Receiver<WsStreamFrame>,
    token: &str,
    device_id: Uuid,
    now_ms: i64,
) {
    let hello_bytes = make_client_hello_wire(1, CURRENT_PROTOCOL_VERSION, token, device_id, now_ms);
    client_tx
        .send(WsStreamFrame::Binary(hello_bytes))
        .await
        .unwrap();
    let server_hello = recv_decoded(client_rx).await;
    assert!(matches!(
        server_hello.payload.body,
        Some(wire_payload::Body::ServerHello(ref sh))
            if sh.negotiated_version == CURRENT_PROTOCOL_VERSION
                && sh.heartbeat_interval_secs == 45
    ));
}

async fn assert_ping_and_message_echo(
    client_tx: &mpsc::Sender<WsStreamFrame>,
    client_rx: &mut mpsc::Receiver<WsStreamFrame>,
    now_ms: i64,
) {
    let ping_req = proto::WirePayload {
        body: Some(wire_payload::Body::Ping(proto::Ping { seq: 42 })),
    };
    let heartbeat_wire = crate::ws::codec::encode_envelope(2, now_ms, ping_req, true).unwrap();
    client_tx
        .send(WsStreamFrame::Binary(heartbeat_wire))
        .await
        .unwrap();
    let reply_env = recv_decoded(client_rx).await;
    assert!(matches!(
        reply_env.payload.body,
        Some(wire_payload::Body::Pong(ref p)) if p.seq == 42
    ));

    let send_req = proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest {
                conversation_id: "c-1".to_owned(),
                client_msg_id: "m-1".to_owned(),
                body_text: "hello".to_owned(),
                ..proto::SendMessageRequest::default()
            },
        )),
    };
    let send_bytes = crate::ws::codec::encode_envelope(3, now_ms, send_req, true).unwrap();
    client_tx
        .send(WsStreamFrame::Binary(send_bytes))
        .await
        .unwrap();
    let ack = recv_decoded(client_rx).await;
    assert_eq!(ack.correlation_id, 3);
    assert!(matches!(
        ack.payload.body,
        Some(wire_payload::Body::SendMessageAck(ref a)) if a.server_msg_id == "srv-1"
    ));
}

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

    // Act 1..3: Handshake + Ping/Pong + SendMessage echo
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

    // Act 4: Hub triggers ForceLogout -> client receives ForceLogout + Close
    assert_eq!(
        hub.force_logout(
            user_id,
            Some(device_id),
            ErrorCode::SessionRevoked,
            1,
            "USER_LOGOUT",
        ),
        1
    );
    let fl = recv_decoded(&mut client_rx).await;
    assert!(matches!(
        fl.payload.body,
        Some(wire_payload::Body::ForceLogout(ref f)) if f.reason == "USER_LOGOUT"
    ));
    assert!(matches!(
        client_rx.recv().await.unwrap(),
        WsStreamFrame::Close {
            code: WS_CLOSE_POLICY_VIOLATION,
            ..
        }
    ));

    server_task.await.unwrap();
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

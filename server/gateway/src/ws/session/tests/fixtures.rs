//! Duplex transport, echo dispatcher, and roundtrip fixtures for `ws::session` unit tests.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{TimeZone, Utc};
use tokio::sync::mpsc;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::AppError;
use chat_common::security::Ed25519JwtCodec;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::codec::{CURRENT_PROTOCOL_VERSION, DecodedEnvelope};
use crate::ws::hub::WsHub;

use super::super::{
    AuthenticatedSession, SessionRevocationChecker, WsCommandDispatcher, WsFrameTransport,
    WsSessionDeps, WsStreamFrame,
};

pub(super) struct DuplexTransport {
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

pub(super) fn make_duplex_pair() -> (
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
pub(super) struct EchoDispatcher;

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

pub(super) fn build_test_deps(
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

pub(super) fn extract_binary(frame: WsStreamFrame) -> Bytes {
    let maybe_bytes = match frame {
        WsStreamFrame::Binary(bytes) => Some(bytes),
        _ => None,
    };
    maybe_bytes.expect("expected binary WebSocket frame")
}

pub(super) fn make_client_hello_wire(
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

pub(super) async fn recv_decoded(client_rx: &mut mpsc::Receiver<WsStreamFrame>) -> DecodedEnvelope {
    let frame = client_rx.recv().await.expect("must receive binary frame");
    crate::ws::codec::decode_envelope(&extract_binary(frame)).expect("decode envelope")
}

pub(super) async fn assert_client_hello_roundtrip(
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

pub(super) async fn assert_ping_and_message_echo(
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

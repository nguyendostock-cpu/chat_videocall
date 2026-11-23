//! Shared mock WebSocket server and framing fixtures for `ws_client` unit tests.

use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use super::super::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, decode_envelope_async, encode_envelope_async,
};

pub(super) fn make_text_payload(len: usize) -> proto::WirePayload {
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

pub(super) fn expect_binary_frame(msg: WsMessage) -> Bytes {
    let maybe_bin = match msg {
        WsMessage::Binary(raw) => Some(raw),
        _ => None,
    };
    maybe_bin.expect("expected binary WebSocket frame")
}

pub(super) async fn recv_decoded_frame<S>(ws: &mut S) -> DecodedEnvelope
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let raw = expect_binary_frame(ws.next().await.expect("frame").expect("ws ok"));
    decode_envelope_async(raw).await.expect("decode frame")
}

pub(super) async fn send_mock_frame<S>(
    ws: &mut S,
    corr_id: u64,
    ts_ms: i64,
    body: wire_payload::Body,
) where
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

pub(super) async fn mock_handshake<S>(ws: &mut S)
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

pub(super) async fn run_mock_ws_server(listener: TcpListener) {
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

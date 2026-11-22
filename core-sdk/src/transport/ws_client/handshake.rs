//! Binary WebSocket TLS setup and `ClientHello` -> `ServerHello` handshake (`api-design.md` §2.1).

use std::sync::Once;
use std::time::Duration;

use bytes::Bytes;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::transport::{CoreErrorCode, TransportError};

use super::codec::{CURRENT_PROTOCOL_VERSION, decode_envelope_async, encode_envelope_async};
use super::connection::WsClientConfig;

/// Default WebSocket keepalive `Ping` cadence (`45 s`, `MED-G3-03`).
pub(super) const DEFAULT_HEARTBEAT_INTERVAL_SECS: u32 = 45;
/// Lower safety clamp for `ServerHello.heartbeat_interval_secs` (`10 s`).
pub(super) const MIN_HEARTBEAT_INTERVAL_SECS: u32 = 10;
/// Upper safety clamp for `ServerHello.heartbeat_interval_secs` (`120 s`).
pub(super) const MAX_HEARTBEAT_INTERVAL_SECS: u32 = 120;

static RUSTLS_PROVIDER_INIT: Once = Once::new();

/// Normalizes `ServerHello.heartbeat_interval_secs` (default `45 s`, clamped `10..=120 s`).
#[must_use]
pub(super) fn normalize_heartbeat_interval(raw_secs: u32) -> Duration {
    let secs = if raw_secs == 0 {
        DEFAULT_HEARTBEAT_INTERVAL_SECS
    } else {
        raw_secs.clamp(MIN_HEARTBEAT_INTERVAL_SECS, MAX_HEARTBEAT_INTERVAL_SECS)
    };
    Duration::from_secs(u64::from(secs))
}

pub(super) fn ensure_rustls_crypto_provider() {
    RUSTLS_PROVIDER_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

pub(super) async fn open_ws_socket(
    config: &WsClientConfig,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    TransportError,
> {
    let (ws_stream, _http_resp) = timeout(
        config.handshake_timeout,
        tokio_tungstenite::connect_async(&config.ws_url),
    )
    .await
    .map_err(|_| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            "websocket connect timed out",
        )
    })?
    .map_err(|err| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            format!("websocket connect failed: {err}"),
        )
    })?;
    Ok(ws_stream)
}

pub(super) async fn send_client_hello<S>(
    ws_stream: &mut S,
    config: &WsClientConfig,
) -> Result<(), TransportError>
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let client_hello = proto::WirePayload {
        body: Some(wire_payload::Body::ClientHello(proto::ClientHello {
            protocol_version: CURRENT_PROTOCOL_VERSION,
            access_token: config.access_token.expose().to_owned(),
            device_id: config.device_id.clone(),
            platform: config.platform as i32,
            app_version: config.app_version.clone(),
            supports_zstd: config.supports_zstd,
            capabilities: config.capabilities.clone(),
        })),
    };
    let hello_bytes =
        encode_envelope_async(1, Utc::now().timestamp_millis(), client_hello, false).await?;
    timeout(
        config.handshake_timeout,
        ws_stream.send(WsMessage::Binary(hello_bytes)),
    )
    .await
    .map_err(|_| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            "ClientHello send timed out",
        )
    })?
    .map_err(|err| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            format!("ClientHello send failed: {err}"),
        )
    })
}

pub(super) async fn await_server_hello<S>(
    ws_stream: &mut S,
    handshake_timeout: Duration,
) -> Result<proto::ServerHello, TransportError>
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let next_msg = timeout(handshake_timeout, ws_stream.next())
        .await
        .map_err(|_| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "ServerHello handshake timed out",
            )
        })?
        .ok_or_else(|| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "websocket closed before ServerHello",
            )
        })?
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                format!("websocket error during handshake: {err}"),
            )
        })?;

    let raw = extract_handshake_binary(next_msg)?;
    let decoded = decode_envelope_async(raw).await?;
    match decoded.payload.body {
        Some(wire_payload::Body::ServerHello(hello)) => Ok(hello),
        Some(wire_payload::Body::ErrorFrame(err)) => Err(TransportError::from_error_frame(&err)),
        Some(wire_payload::Body::ForceLogout(logout)) => {
            let code = CoreErrorCode::from_proto_i32(logout.code);
            Err(TransportError::new(code, logout.reason).with_retryable(false))
        }
        _ => Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "first server frame was not ServerHello",
        )),
    }
}

fn extract_handshake_binary(msg: WsMessage) -> Result<Bytes, TransportError> {
    match msg {
        WsMessage::Binary(bytes) => Ok(bytes),
        WsMessage::Close(frame) => {
            let reason = frame.map_or_else(
                || "server closed websocket during handshake".to_owned(),
                |f| format!("server closed websocket ({}): {}", f.code, f.reason),
            );
            Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                reason,
            ))
        }
        WsMessage::Text(_) => Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "unexpected text frame during binary websocket handshake",
        )),
        _ => Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "unexpected control frame before ServerHello",
        )),
    }
}

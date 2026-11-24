//! WebSocket `ClientHello` / `ServerHello` handshake, `EdDSA` JWT & `revoked_sessions` guard (`WP-03`).

use std::time::Duration;

use bytes::Bytes;
use metrics::counter;
use tracing::{debug, warn};
use uuid::Uuid;

use chat_common::config::MAX_TEXT_BYTES;
use chat_common::error::{AppError, ErrorCode};
use chat_common::security::{AccessTokenClaims, Redacted};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::codec::{
    CURRENT_PROTOCOL_VERSION, MAX_WS_FRAME_BYTES, decode_envelope_async, encode_envelope_async,
};

use super::frame_io::{ErrorCloseSpec, send_close_best_effort, send_error_and_close_best_effort};
use super::revocation::{AuthenticatedSession, SessionCapabilities};
use super::{WsFrameTransport, WsSessionDeps, WsStreamFrame};

/// Mandatory timeout to receive `ClientHello` after WebSocket upgrade (5 seconds, `api-design.md` §2.1).
pub const CLIENT_HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// Default foreground heartbeat interval advertised in `ServerHello` (45 seconds, `api-design.md` §2.2).
pub const DEFAULT_HEARTBEAT_INTERVAL_SECS: u32 = 45;

/// Standard RFC 6455 WebSocket close status codes used by the gateway.
pub const WS_CLOSE_NORMAL: u16 = 1000;
pub const WS_CLOSE_GOING_AWAY: u16 = 1001;
pub const WS_CLOSE_UNSUPPORTED_DATA: u16 = 1003;
pub const WS_CLOSE_POLICY_VIOLATION: u16 = 1008;
pub const WS_CLOSE_MESSAGE_TOO_BIG: u16 = 1009;

enum HandshakeTransportFailure {
    TextFrame,
    ClosedOrIo,
}

pub(super) async fn perform_client_hello_handshake<T: WsFrameTransport>(
    transport: &mut T,
    conn_id: Uuid,
    deps: &WsSessionDeps,
) -> Option<AuthenticatedSession> {
    let raw_binary = receive_client_hello_bytes(transport, conn_id, deps).await?;
    let (correlation_id, hello) = decode_client_hello(transport, raw_binary, deps).await?;
    validate_client_hello_and_reply(transport, conn_id, correlation_id, hello, deps).await
}

async fn receive_client_hello_bytes<T: WsFrameTransport>(
    transport: &mut T,
    conn_id: Uuid,
    deps: &WsSessionDeps,
) -> Option<Bytes> {
    let handshake_fut = wait_for_client_hello_frame(transport);
    match tokio::time::timeout(deps.handshake_timeout, handshake_fut).await {
        Ok(Ok(bytes)) => Some(bytes),
        Ok(Err(HandshakeTransportFailure::TextFrame)) => {
            send_close_best_effort(transport, WS_CLOSE_UNSUPPORTED_DATA, "binary frames only")
                .await;
            None
        }
        Ok(Err(HandshakeTransportFailure::ClosedOrIo)) => None,
        Err(_elapsed) => {
            warn!(
                service = "gateway",
                conn_id = %conn_id,
                timeout_ms = u64::try_from(deps.handshake_timeout.as_millis()).unwrap_or(5_000),
                "WebSocket ClientHello handshake timed out"
            );
            counter!("ws_handshake_failures_total", "reason" => "timeout").increment(1);
            let err = AppError::Auth {
                code: ErrorCode::Unauthenticated,
            };
            send_error_and_close_best_effort(
                transport,
                ErrorCloseSpec {
                    correlation_id: 0,
                    err: &err,
                    sent_at_ms: deps.clock.now_unix_millis(),
                    supports_zstd: false,
                    close_code: WS_CLOSE_POLICY_VIOLATION,
                    close_reason: "ClientHello timeout",
                },
            )
            .await;
            None
        }
    }
}

async fn wait_for_client_hello_frame<T: WsFrameTransport>(
    transport: &mut T,
) -> Result<Bytes, HandshakeTransportFailure> {
    loop {
        match transport.recv_frame().await {
            Some(Ok(WsStreamFrame::Binary(bytes))) => return Ok(bytes),
            Some(Ok(WsStreamFrame::Text)) => return Err(HandshakeTransportFailure::TextFrame),
            Some(Ok(WsStreamFrame::Ping(data))) => {
                if let Err(err) = transport.send_frame(WsStreamFrame::Pong(data)).await {
                    debug!(service = "gateway", error = %err, "failed to send Pong during handshake");
                }
            }
            Some(Ok(WsStreamFrame::Pong(_))) => {}
            Some(Ok(WsStreamFrame::Close { .. }) | Err(_)) | None => {
                return Err(HandshakeTransportFailure::ClosedOrIo);
            }
        }
    }
}

async fn decode_client_hello<T: WsFrameTransport>(
    transport: &mut T,
    raw_binary: Bytes,
    deps: &WsSessionDeps,
) -> Option<(u64, proto::ClientHello)> {
    let decoded = match decode_envelope_async(raw_binary).await {
        Ok(env) => env,
        Err(err) => {
            let close_code = if matches!(err, AppError::PayloadTooLarge { .. }) {
                WS_CLOSE_MESSAGE_TOO_BIG
            } else {
                WS_CLOSE_POLICY_VIOLATION
            };
            send_error_and_close_best_effort(
                transport,
                ErrorCloseSpec {
                    correlation_id: 0,
                    err: &err,
                    sent_at_ms: deps.clock.now_unix_millis(),
                    supports_zstd: false,
                    close_code,
                    close_reason: err.error_code().as_str(),
                },
            )
            .await;
            return None;
        }
    };

    let Some(wire_payload::Body::ClientHello(hello)) = decoded.payload.body else {
        let err = AppError::Auth {
            code: ErrorCode::Unauthenticated,
        };
        send_error_and_close_best_effort(
            transport,
            ErrorCloseSpec {
                correlation_id: decoded.correlation_id,
                err: &err,
                sent_at_ms: deps.clock.now_unix_millis(),
                supports_zstd: false,
                close_code: WS_CLOSE_POLICY_VIOLATION,
                close_reason: "expected ClientHello",
            },
        )
        .await;
        return None;
    };

    Some((decoded.correlation_id, hello))
}

async fn validate_client_hello_and_reply<T: WsFrameTransport>(
    transport: &mut T,
    conn_id: Uuid,
    correlation_id: u64,
    hello: proto::ClientHello,
    deps: &WsSessionDeps,
) -> Option<AuthenticatedSession> {
    let now_ms = deps.clock.now_unix_millis();
    let claims = match verify_client_hello_auth(conn_id, &hello, deps) {
        Ok(claims) => claims,
        Err((metric_reason, err)) => {
            counter!("ws_handshake_failures_total", "reason" => metric_reason).increment(1);
            send_error_and_close_best_effort(
                transport,
                ErrorCloseSpec {
                    correlation_id,
                    err: &err,
                    sent_at_ms: now_ms,
                    supports_zstd: false,
                    close_code: WS_CLOSE_POLICY_VIOLATION,
                    close_reason: err.error_code().as_str(),
                },
            )
            .await;
            return None;
        }
    };

    send_server_hello(
        transport,
        conn_id,
        correlation_id,
        now_ms,
        hello.supports_zstd,
        deps,
    )
    .await?;

    let platform =
        proto::Platform::try_from(hello.platform).unwrap_or(proto::Platform::Unspecified);
    let capabilities = SessionCapabilities::from_wire(&hello.capabilities);
    Some(AuthenticatedSession {
        conn_id,
        user_id: claims.sub,
        device_id: claims.did,
        session_ver: claims.sver,
        supports_zstd: hello.supports_zstd,
        protocol_version: CURRENT_PROTOCOL_VERSION,
        platform,
        app_version: hello.app_version,
        capabilities,
    })
}

async fn send_server_hello<T: WsFrameTransport>(
    transport: &mut T,
    conn_id: Uuid,
    correlation_id: u64,
    now_ms: i64,
    supports_zstd: bool,
    deps: &WsSessionDeps,
) -> Option<()> {
    let server_hello = proto::WirePayload {
        body: Some(wire_payload::Body::ServerHello(proto::ServerHello {
            negotiated_version: CURRENT_PROTOCOL_VERSION,
            server_time_ms: now_ms,
            heartbeat_interval_secs: DEFAULT_HEARTBEAT_INTERVAL_SECS,
            max_text_bytes: MAX_TEXT_BYTES,
            max_ws_frame_bytes: u32::try_from(MAX_WS_FRAME_BYTES).unwrap_or(262_144),
            server_ttl_days: deps.server_ttl_days(),
        })),
    };

    let encoded_hello =
        match encode_envelope_async(correlation_id, now_ms, server_hello, supports_zstd).await {
            Ok(bytes) => bytes,
            Err(err) => {
                warn!(
                    service = "gateway",
                    conn_id = %conn_id,
                    error_code = err.error_code().as_str(),
                    "failed to encode ServerHello"
                );
                return None;
            }
        };

    transport
        .send_frame(WsStreamFrame::Binary(encoded_hello))
        .await
        .ok()
}

fn verify_client_hello_auth(
    conn_id: Uuid,
    hello: &proto::ClientHello,
    deps: &WsSessionDeps,
) -> Result<AccessTokenClaims, (&'static str, AppError)> {
    if hello.protocol_version != CURRENT_PROTOCOL_VERSION {
        warn!(
            service = "gateway",
            conn_id = %conn_id,
            client_protocol_version = hello.protocol_version,
            expected_protocol_version = CURRENT_PROTOCOL_VERSION,
            "rejecting WebSocket client with unsupported protocol_version"
        );
        return Err(("upgrade_required", AppError::UpgradeRequired));
    }

    // Wrap JWT immediately in Redacted<String> so it is zeroized on drop and never logged.
    let redacted_token = Redacted::new(hello.access_token.clone());
    let claims = deps
        .jwt_codec
        .verify_access_token(redacted_token.expose(), deps.clock.now_unix_secs())
        .map_err(|err| ("jwt_invalid", err))?;
    drop(redacted_token);

    if Uuid::parse_str(&hello.device_id).ok() != Some(claims.did) {
        return Err((
            "device_mismatch",
            AppError::Auth {
                code: ErrorCode::Unauthenticated,
            },
        ));
    }

    if deps
        .revocation_checker
        .is_session_revoked(claims.did, claims.sver)
    {
        warn!(
            service = "gateway",
            conn_id = %conn_id,
            user_id = %claims.sub,
            device_id = %claims.did,
            session_ver = claims.sver,
            "rejecting revoked WebSocket session during ClientHello"
        );
        return Err((
            "session_revoked",
            AppError::Auth {
                code: ErrorCode::SessionRevoked,
            },
        ));
    }

    Ok(claims)
}

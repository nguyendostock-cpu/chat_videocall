//! Authenticated WebSocket frame loop, `Ping`/`Pong`, draining guard, and [`WsCommandDispatcher`].

use std::fmt;

use async_trait::async_trait;
use bytes::Bytes;

use chat_common::error::{AppError, ErrorCode};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::codec::{self, decode_envelope_async};
use crate::ws::hub::ConnectionRegistration;
use crate::ws::send_queue::{FramePriority, WsSendQueueSender};

use super::frame_io::{
    ErrorCloseSpec, enqueue_error_frame, enqueue_reply, handle_force_close_event,
    handle_outbound_frame, send_close_best_effort, send_error_and_close_best_effort,
};
use super::handshake::{
    WS_CLOSE_MESSAGE_TOO_BIG, WS_CLOSE_POLICY_VIOLATION, WS_CLOSE_UNSUPPORTED_DATA,
};
use super::revocation::AuthenticatedSession;
use super::{WsFrameTransport, WsSessionDeps, WsStreamFrame};

/// Clean boundary trait for `WP-09` to wire `chat-sync-engine` (watermark sync, seq allocator,
/// edit/revoke tombstones, group fanout, call signaling) into the WebSocket session loop.
#[async_trait]
pub trait WsCommandDispatcher: Send + Sync + fmt::Debug {
    /// Processes one authenticated client `WirePayload` and optionally returns a response payload
    /// that the session sends back with the matching `correlation_id`.
    async fn dispatch(
        &self,
        session: &AuthenticatedSession,
        correlation_id: u64,
        payload: proto::WirePayload,
    ) -> Result<Option<proto::WirePayload>, AppError>;

    /// Lifecycle callback invoked immediately after `ServerHello` and hub registration.
    async fn on_connected(&self, _session: &AuthenticatedSession) {}

    /// Lifecycle callback invoked once when the session closes for any reason.
    async fn on_disconnected(&self, _session: &AuthenticatedSession) {}
}

/// No-op command dispatcher returning `Ok(None)` (useful for handshake/lifecycle tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopCommandDispatcher;

#[async_trait]
impl WsCommandDispatcher for NoopCommandDispatcher {
    async fn dispatch(
        &self,
        _session: &AuthenticatedSession,
        _correlation_id: u64,
        _payload: proto::WirePayload,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        Ok(None)
    }
}

pub(super) async fn run_authenticated_loop<T: WsFrameTransport>(
    transport: &mut T,
    session: &AuthenticatedSession,
    deps: &WsSessionDeps,
    reg: &mut ConnectionRegistration,
) {
    let idle_timeout = session.capabilities.idle_timeout();
    let idle_sleep = tokio::time::sleep(idle_timeout);
    tokio::pin!(idle_sleep);
    loop {
        let keep_going = tokio::select! {
            biased;
            changed = reg.force_close_rx.changed() => {
                handle_force_close_event(transport, changed.is_ok(), &reg.force_close_rx).await
            }
            outbound = reg.receiver.recv() => {
                handle_outbound_frame(transport, outbound, reg.receiver.was_evicted_slow_consumer()).await
            }
            inbound = transport.recv_frame() => {
                idle_sleep.as_mut().reset(tokio::time::Instant::now() + idle_timeout);
                handle_inbound_frame(transport, session, deps, &reg.sender, inbound).await
            }
            () = &mut idle_sleep => {
                send_close_best_effort(transport, WS_CLOSE_POLICY_VIOLATION, "idle timeout").await;
                false
            }
        };
        if !keep_going {
            break;
        }
    }
}

async fn handle_inbound_frame<T: WsFrameTransport>(
    transport: &mut T,
    session: &AuthenticatedSession,
    deps: &WsSessionDeps,
    sender: &WsSendQueueSender,
    inbound: Option<Result<WsStreamFrame, String>>,
) -> bool {
    match inbound {
        Some(Ok(WsStreamFrame::Binary(raw))) => {
            handle_inbound_binary(transport, session, deps, sender, raw).await
        }
        Some(Ok(WsStreamFrame::Text)) => {
            send_close_best_effort(transport, WS_CLOSE_UNSUPPORTED_DATA, "binary frames only")
                .await;
            false
        }
        Some(Ok(WsStreamFrame::Ping(data))) => transport
            .send_frame(WsStreamFrame::Pong(data))
            .await
            .is_ok(),
        Some(Ok(WsStreamFrame::Pong(_))) => true,
        Some(Ok(WsStreamFrame::Close { .. }) | Err(_)) | None => false,
    }
}

async fn handle_inbound_binary<T: WsFrameTransport>(
    transport: &mut T,
    session: &AuthenticatedSession,
    deps: &WsSessionDeps,
    sender: &WsSendQueueSender,
    raw: Bytes,
) -> bool {
    let decoded = match decode_envelope_async(raw).await {
        Ok(env) => env,
        Err(err) => {
            let now_ms = deps.clock.now_unix_millis();
            if matches!(err, AppError::PayloadTooLarge { .. }) {
                send_error_and_close_best_effort(
                    transport,
                    ErrorCloseSpec {
                        correlation_id: 0,
                        err: &err,
                        sent_at_ms: now_ms,
                        supports_zstd: session.supports_zstd,
                        close_code: WS_CLOSE_MESSAGE_TOO_BIG,
                        close_reason: "PAYLOAD_TOO_LARGE",
                    },
                )
                .await;
                return false;
            }
            return enqueue_error_frame(sender, 0, &err, now_ms, session.supports_zstd).await;
        }
    };

    if deps
        .revocation_checker
        .is_session_revoked(session.device_id, session.session_ver)
    {
        let err = AppError::Auth {
            code: ErrorCode::SessionRevoked,
        };
        send_error_and_close_best_effort(
            transport,
            ErrorCloseSpec {
                correlation_id: decoded.correlation_id,
                err: &err,
                sent_at_ms: deps.clock.now_unix_millis(),
                supports_zstd: session.supports_zstd,
                close_code: WS_CLOSE_POLICY_VIOLATION,
                close_reason: "SESSION_REVOKED",
            },
        )
        .await;
        return false;
    }

    dispatch_decoded_envelope(session, deps, sender, decoded).await
}

async fn dispatch_decoded_envelope(
    session: &AuthenticatedSession,
    deps: &WsSessionDeps,
    sender: &WsSendQueueSender,
    decoded: codec::DecodedEnvelope,
) -> bool {
    if let Some(keep_going) = try_handle_builtin_payload(session, deps, sender, &decoded).await {
        return keep_going;
    }

    let _in_flight = deps.hub.track_in_flight();
    match deps
        .dispatcher
        .dispatch(session, decoded.correlation_id, decoded.payload)
        .await
    {
        Ok(Some(reply)) => {
            let priority = if codec::is_typing_indicator(&reply) {
                FramePriority::DroppableTyping
            } else {
                FramePriority::Normal
            };
            enqueue_reply(
                sender,
                decoded.correlation_id,
                deps.clock.now_unix_millis(),
                reply,
                session.supports_zstd,
                priority,
            )
            .await
        }
        Ok(None) => true,
        Err(err) => {
            enqueue_error_frame(
                sender,
                decoded.correlation_id,
                &err,
                deps.clock.now_unix_millis(),
                session.supports_zstd,
            )
            .await
        }
    }
}

async fn try_handle_builtin_payload(
    session: &AuthenticatedSession,
    deps: &WsSessionDeps,
    sender: &WsSendQueueSender,
    decoded: &codec::DecodedEnvelope,
) -> Option<bool> {
    match &decoded.payload.body {
        Some(wire_payload::Body::Ping(ping_req)) => {
            let now_ms = deps.clock.now_unix_millis();
            let reply_payload = proto::WirePayload {
                body: Some(wire_payload::Body::Pong(proto::Pong {
                    seq: ping_req.seq,
                    server_time_ms: now_ms,
                })),
            };
            Some(
                enqueue_reply(
                    sender,
                    decoded.correlation_id,
                    now_ms,
                    reply_payload,
                    session.supports_zstd,
                    FramePriority::Control,
                )
                .await,
            )
        }
        Some(wire_payload::Body::Pong(_)) => Some(true),
        Some(
            wire_payload::Body::SendMessageRequest(_)
            | wire_payload::Body::EditMessageRequest(_)
            | wire_payload::Body::RevokeMessageRequest(_),
        ) if deps.hub.is_draining() => {
            let err = AppError::ExternalUnavailable {
                service: "gateway_draining",
            };
            Some(
                enqueue_error_frame(
                    sender,
                    decoded.correlation_id,
                    &err,
                    deps.clock.now_unix_millis(),
                    session.supports_zstd,
                )
                .await,
            )
        }
        _ => None,
    }
}

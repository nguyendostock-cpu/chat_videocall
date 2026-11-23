//! Outbound frame encoding, close-frame transmission, and force-close handling for WS sessions.

use tracing::debug;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::codec::encode_envelope_async;
use crate::ws::hub::ForceCloseReason;
use crate::ws::send_queue::{EnqueueError, FramePriority, OutboundFrame, WsSendQueueSender};

use super::handshake::{WS_CLOSE_GOING_AWAY, WS_CLOSE_POLICY_VIOLATION};
use super::{WsFrameTransport, WsStreamFrame};

pub(super) struct ErrorCloseSpec<'a> {
    pub(super) correlation_id: u64,
    pub(super) err: &'a AppError,
    pub(super) sent_at_ms: i64,
    pub(super) supports_zstd: bool,
    pub(super) close_code: u16,
    pub(super) close_reason: &'a str,
}

pub(super) async fn send_error_and_close<T: WsFrameTransport>(
    transport: &mut T,
    spec: ErrorCloseSpec<'_>,
) -> Result<(), String> {
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::ErrorFrame(
            spec.err.to_proto_error_frame(),
        )),
    };
    if let Ok(bytes) = encode_envelope_async(
        spec.correlation_id,
        spec.sent_at_ms,
        payload,
        spec.supports_zstd,
    )
    .await
        && let Err(err) = transport.send_frame(WsStreamFrame::Binary(bytes)).await
    {
        debug!(service = "gateway", error = %err, "failed to send WS error frame before close");
    }
    send_close_frame(transport, spec.close_code, spec.close_reason).await
}

pub(super) async fn send_close_frame<T: WsFrameTransport>(
    transport: &mut T,
    code: u16,
    reason: &str,
) -> Result<(), String> {
    transport
        .send_frame(WsStreamFrame::Close {
            code,
            reason: reason.to_owned(),
        })
        .await
}

pub(super) async fn send_close_best_effort<T: WsFrameTransport>(
    transport: &mut T,
    code: u16,
    reason: &str,
) {
    if let Err(err) = send_close_frame(transport, code, reason).await {
        debug!(service = "gateway", close_code = code, error = %err, "WS close frame send failed");
    }
}

pub(super) async fn send_error_and_close_best_effort<T: WsFrameTransport>(
    transport: &mut T,
    spec: ErrorCloseSpec<'_>,
) {
    let close_code = spec.close_code;
    if let Err(err) = send_error_and_close(transport, spec).await {
        debug!(
            service = "gateway",
            close_code,
            error = %err,
            "WS error-and-close send failed"
        );
    }
}

pub(super) async fn handle_force_close_event<T: WsFrameTransport>(
    transport: &mut T,
    channel_open: bool,
    force_close_rx: &tokio::sync::watch::Receiver<Option<ForceCloseReason>>,
) -> bool {
    if !channel_open {
        return true;
    }
    let Some(close_reason) = force_close_rx.borrow().clone() else {
        return true;
    };
    let (code, text) = match close_reason {
        ForceCloseReason::ForceLogout { code } => (WS_CLOSE_POLICY_VIOLATION, code.as_str()),
        ForceCloseReason::ShutdownDeadlineElapsed => (WS_CLOSE_GOING_AWAY, "shutdown deadline"),
    };
    send_close_best_effort(transport, code, text).await;
    false
}

pub(super) async fn handle_outbound_frame<T: WsFrameTransport>(
    transport: &mut T,
    outbound: Option<OutboundFrame>,
    evicted_slow_consumer: bool,
) -> bool {
    let Some(frame) = outbound else {
        let (code, reason) = if evicted_slow_consumer {
            (WS_CLOSE_POLICY_VIOLATION, "slow consumer")
        } else {
            (WS_CLOSE_GOING_AWAY, "closing")
        };
        send_close_best_effort(transport, code, reason).await;
        return false;
    };

    let should_close = frame.close_after_send;
    if transport
        .send_frame(WsStreamFrame::Binary(frame.bytes))
        .await
        .is_err()
    {
        return false;
    }
    if should_close {
        send_close_best_effort(transport, WS_CLOSE_POLICY_VIOLATION, "session closed").await;
        return false;
    }
    true
}

pub(super) async fn enqueue_reply(
    sender: &WsSendQueueSender,
    correlation_id: u64,
    sent_at_ms: i64,
    payload: proto::WirePayload,
    supports_zstd: bool,
    priority: FramePriority,
) -> bool {
    let Ok(bytes) = encode_envelope_async(correlation_id, sent_at_ms, payload, supports_zstd).await
    else {
        return true;
    };
    !matches!(
        sender.try_enqueue(OutboundFrame::new(bytes, priority)),
        Err(EnqueueError::SlowConsumerPerConnCap { .. }
            | EnqueueError::SlowConsumerGlobalCap { .. }
            | EnqueueError::Closed)
    )
}

pub(super) async fn enqueue_error_frame(
    sender: &WsSendQueueSender,
    correlation_id: u64,
    err: &AppError,
    sent_at_ms: i64,
    supports_zstd: bool,
) -> bool {
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::ErrorFrame(err.to_proto_error_frame())),
    };
    enqueue_reply(
        sender,
        correlation_id,
        sent_at_ms,
        payload,
        supports_zstd,
        FramePriority::Control,
    )
    .await
}

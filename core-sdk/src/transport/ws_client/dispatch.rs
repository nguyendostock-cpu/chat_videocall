//! Inbound binary WebSocket envelope dispatch, `ServerDraining`/`ForceLogout` push emission,
//! and correlated request/response waiter resolution.

use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::transport::backoff::compute_drain_reconnect_delay_ms;
use crate::transport::{CoreErrorCode, TransportError};

use super::codec::DecodedEnvelope;
use super::connection::{PendingMap, WsPushEvent};
use super::heartbeat::respond_to_inbound_ping;
use super::io_loop::WsIoLoopCtx;

/// Dispatches a decoded inbound envelope; returns `true` when `ForceLogout` requires closing.
pub(super) async fn dispatch_inbound_envelope(decoded: DecodedEnvelope, ctx: &WsIoLoopCtx) -> bool {
    match decoded.payload.body {
        Some(wire_payload::Body::Ping(ping)) => {
            respond_to_inbound_ping(
                decoded.correlation_id,
                ping,
                &ctx.self_outbound_tx,
                ctx.supports_zstd,
            )
            .await;
            false
        }
        Some(wire_payload::Body::ServerDraining(draining)) => {
            emit_server_draining(draining, &ctx.push_tx).await;
            false
        }
        Some(wire_payload::Body::ForceLogout(logout)) => {
            emit_force_logout(logout, &ctx.push_tx).await;
            true
        }
        Some(wire_payload::Body::ErrorFrame(err)) if decoded.correlation_id > 0 => {
            dispatch_correlated_error(decoded.correlation_id, err, ctx).await;
            false
        }
        _ => {
            dispatch_payload_or_push(decoded, ctx).await;
            false
        }
    }
}

/// Fails all in-flight correlated request waiters when the WebSocket disconnects.
pub(super) fn fail_all_pending(pending: &Arc<Mutex<PendingMap>>, reason: &str) {
    if let Ok(mut guard) = pending.lock() {
        for (_, waiter) in guard.drain() {
            // Caller may have dropped its waiter after local timeout/cancel.
            let _ = waiter.send(Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                reason.to_owned(),
            )));
        }
    }
}

async fn emit_server_draining(
    draining: proto::ServerDraining,
    push_tx: &mpsc::Sender<WsPushEvent>,
) {
    let delay_ms = compute_drain_reconnect_delay_ms(
        draining.reconnect_jitter_min_ms,
        draining.reconnect_jitter_max_ms,
    );
    info!(
        target: "core_sdk::transport::ws_client",
        reconnect_delay_ms = delay_ms,
        shutdown_deadline_ms = draining.shutdown_deadline_ms,
        "received ServerDraining notice"
    );
    if push_tx
        .send(WsPushEvent::ServerDraining {
            reconnect_delay_ms: delay_ms,
            shutdown_deadline_ms: draining.shutdown_deadline_ms,
            reason: draining.reason,
        })
        .await
        .is_err()
    {
        warn!(
            target: "core_sdk::transport::ws_client",
            "dropped ServerDraining push event because consumer closed"
        );
    }
}

async fn emit_force_logout(logout: proto::ForceLogout, push_tx: &mpsc::Sender<WsPushEvent>) {
    let code = CoreErrorCode::from_proto_i32(logout.code);
    warn!(
        target: "core_sdk::transport::ws_client",
        error_code = code.as_str(),
        revoked_session_ver = logout.revoked_session_ver,
        "received ForceLogout from server"
    );
    if push_tx
        .send(WsPushEvent::ForceLogout {
            code,
            revoked_session_ver: logout.revoked_session_ver,
            reason: logout.reason,
        })
        .await
        .is_err()
    {
        warn!(
            target: "core_sdk::transport::ws_client",
            "dropped ForceLogout push event because consumer closed"
        );
    }
}

async fn dispatch_correlated_error(corr_id: u64, err: proto::ErrorFrame, ctx: &WsIoLoopCtx) {
    if let Some(waiter) = take_pending(&ctx.pending, corr_id) {
        // Caller may have dropped its oneshot receiver after timeout.
        let _ = waiter.send(Err(TransportError::from_error_frame(&err)));
    } else if ctx
        .push_tx
        .send(WsPushEvent::ServerPush(Box::new(proto::WirePayload {
            body: Some(wire_payload::Body::ErrorFrame(err)),
        })))
        .await
        .is_err()
    {
        warn!(
            target: "core_sdk::transport::ws_client",
            "dropped uncorrelated ErrorFrame push because consumer closed"
        );
    }
}

async fn dispatch_payload_or_push(decoded: DecodedEnvelope, ctx: &WsIoLoopCtx) {
    if decoded.correlation_id > 0
        && let Some(waiter) = take_pending(&ctx.pending, decoded.correlation_id)
    {
        // Caller may have dropped its oneshot receiver after timeout.
        let _ = waiter.send(Ok(decoded.payload));
        return;
    }
    if ctx
        .push_tx
        .send(WsPushEvent::ServerPush(Box::new(decoded.payload)))
        .await
        .is_err()
    {
        warn!(
            target: "core_sdk::transport::ws_client",
            "dropped server push payload because consumer closed"
        );
    }
}

fn take_pending(
    pending: &Arc<Mutex<PendingMap>>,
    corr_id: u64,
) -> Option<oneshot::Sender<Result<proto::WirePayload, TransportError>>> {
    pending
        .lock()
        .ok()
        .and_then(|mut guard| guard.remove(&corr_id))
}

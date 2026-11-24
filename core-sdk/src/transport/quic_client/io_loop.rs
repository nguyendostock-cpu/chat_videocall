//! Background bidirectional QUIC stream I/O loop with Mars Smart Heartbeat (`US-045`),
//! Ping piggybacking, `ServerDraining`/`ForceLogout` dispatch, and Background zero-timer shutdown.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until};
use tracing::{info, warn};

use crate::transport::backoff::compute_drain_reconnect_delay_ms;
use crate::transport::smart_heartbeat::{
    SmartHeartbeatAction, SmartHeartbeatConfig, SmartHeartbeatEngine, SmartHeartbeatTracker,
};
use crate::transport::ws_client::{
    DecodedEnvelope, WsLifecycleState, WsPushEvent, decode_envelope_async, encode_envelope_async,
};
use crate::transport::{CoreErrorCode, TransportError};

use super::framing::{read_framed_envelope, write_framed_envelope};

pub(super) type QuicPendingMap =
    HashMap<u64, oneshot::Sender<Result<proto::WirePayload, TransportError>>>;

pub(super) enum QuicOutboundCmd {
    Frame(Bytes),
    SetLifecycle {
        state: WsLifecycleState,
        has_active_call: bool,
    },
    NetworkProfileChanged {
        profile_key: String,
    },
    Close,
}

pub(super) struct QuicIoLoopCtx {
    pub(super) connection: quinn::Connection,
    pub(super) self_outbound_tx: mpsc::Sender<QuicOutboundCmd>,
    pub(super) push_tx: mpsc::Sender<WsPushEvent>,
    pub(super) pending: Arc<Mutex<QuicPendingMap>>,
    pub(super) supports_zstd: bool,
    pub(super) heartbeat_config: SmartHeartbeatConfig,
    pub(super) heartbeat_tracker: Arc<SmartHeartbeatTracker>,
    pub(super) network_profile_key: String,
}

struct LoopSmartHeartbeat {
    origin: Instant,
    engine: SmartHeartbeatEngine,
}

impl LoopSmartHeartbeat {
    fn new(ctx: &QuicIoLoopCtx) -> Self {
        let origin = Instant::now();
        let initial = ctx.heartbeat_tracker.current_interval();
        Self {
            origin,
            engine: SmartHeartbeatEngine::new(
                initial,
                ctx.heartbeat_config,
                &ctx.network_profile_key,
                0,
            ),
        }
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn next_deadline_instant(&self) -> Instant {
        self.origin + Duration::from_millis(self.engine.next_deadline_ms())
    }
}

pub(super) async fn run_quic_io_loop(
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    mut outbound_rx: mpsc::Receiver<QuicOutboundCmd>,
    ctx: QuicIoLoopCtx,
) {
    let mut keepalive = LoopSmartHeartbeat::new(&ctx);

    let disconnect_reason = loop {
        if let Some(reason) =
            poll_quic_step(&mut send, &mut recv, &mut outbound_rx, &mut keepalive, &ctx).await
        {
            break reason;
        }
    };

    let _ = send.finish();
    ctx.connection
        .close(quinn::VarInt::from_u32(0), disconnect_reason.as_bytes());
    fail_all_pending(&ctx.pending, &disconnect_reason);
    let _ = ctx
        .push_tx
        .send(WsPushEvent::Disconnected {
            reason: disconnect_reason,
        })
        .await;
}

async fn poll_quic_step(
    send: &mut quinn::SendStream,
    recv: &mut quinn::RecvStream,
    outbound_rx: &mut mpsc::Receiver<QuicOutboundCmd>,
    keepalive: &mut LoopSmartHeartbeat,
    ctx: &QuicIoLoopCtx,
) -> Option<String> {
    let deadline = keepalive.next_deadline_instant();
    tokio::select! {
        maybe_cmd = outbound_rx.recv() => {
            handle_outbound_cmd(send, maybe_cmd, keepalive, ctx).await
        }
        frame_res = read_framed_envelope(recv) => {
            handle_inbound_frame(frame_res, keepalive, ctx).await
        }
        () = sleep_until(deadline) => {
            handle_heartbeat_deadline(send, keepalive, ctx).await
        }
    }
}

async fn handle_outbound_cmd(
    send: &mut quinn::SendStream,
    maybe_cmd: Option<QuicOutboundCmd>,
    keepalive: &mut LoopSmartHeartbeat,
    ctx: &QuicIoLoopCtx,
) -> Option<String> {
    match maybe_cmd {
        Some(QuicOutboundCmd::Frame(wire_bytes)) => {
            if let Err(err) = write_framed_envelope(send, &wire_bytes).await {
                return Some(err.to_string());
            }
            let now_ms = keepalive.elapsed_ms();
            keepalive.engine.on_data_sent(now_ms);
            None
        }
        Some(QuicOutboundCmd::SetLifecycle {
            state,
            has_active_call,
        }) => {
            let now_ms = keepalive.elapsed_ms();
            keepalive
                .engine
                .set_lifecycle(state, has_active_call, now_ms);
            None
        }
        Some(QuicOutboundCmd::NetworkProfileChanged { profile_key }) => {
            let now_ms = keepalive.elapsed_ms();
            let next = keepalive
                .engine
                .on_network_profile_changed(&profile_key, now_ms);
            let _ = ctx
                .heartbeat_tracker
                .on_network_profile_changed(&profile_key);
            info!(
                target: "core_sdk::transport::quic_client",
                next_interval_ms = u64::try_from(next.as_millis()).unwrap_or(u64::MAX),
                "reset Mars Smart Heartbeat on network profile switch"
            );
            None
        }
        Some(QuicOutboundCmd::Close) | None => Some("closed by client".to_owned()),
    }
}

async fn handle_inbound_frame(
    frame_res: Result<Bytes, TransportError>,
    keepalive: &mut LoopSmartHeartbeat,
    ctx: &QuicIoLoopCtx,
) -> Option<String> {
    let raw = match frame_res {
        Ok(bytes) => bytes,
        Err(err) => return Some(err.to_string()),
    };
    let decoded = match decode_envelope_async(raw).await {
        Ok(env) => env,
        Err(err) => {
            warn!(
                target: "core_sdk::transport::quic_client",
                error_code = err.code().as_str(),
                "closing QUIC session after invalid/oversized inbound frame"
            );
            return Some(err.to_string());
        }
    };
    let now_ms = keepalive.elapsed_ms();
    if matches!(decoded.payload.body, Some(wire_payload::Body::Pong(_))) {
        let _ = keepalive.engine.on_pong_received(now_ms);
        let _ = ctx.heartbeat_tracker.record_probe_success();
    } else {
        keepalive.engine.on_data_received(now_ms);
    }

    if dispatch_inbound_envelope(decoded, ctx).await {
        return Some("force logout received".to_owned());
    }
    None
}

async fn handle_heartbeat_deadline(
    send: &mut quinn::SendStream,
    keepalive: &mut LoopSmartHeartbeat,
    ctx: &QuicIoLoopCtx,
) -> Option<String> {
    let now_ms = keepalive.elapsed_ms();
    match keepalive.engine.poll(now_ms) {
        SmartHeartbeatAction::WaitUntil { .. } => None,
        SmartHeartbeatAction::SendPing { seq } => {
            send_application_ping(send, seq, ctx.supports_zstd).await
        }
        SmartHeartbeatAction::ProbeFailedTimeout { .. } => Some(record_probe_timeout_close(ctx)),
        SmartHeartbeatAction::ShutdownBackground => Some(log_background_idle_close()),
    }
}

fn record_probe_timeout_close(ctx: &QuicIoLoopCtx) -> String {
    let next = ctx.heartbeat_tracker.record_probe_failure();
    warn!(
        target: "core_sdk::transport::quic_client",
        next_interval_ms = u64::try_from(next.as_millis()).unwrap_or(u64::MAX),
        "QUIC smart heartbeat probe timed out; dropping to safe 30s cadence"
    );
    "heartbeat timeout".to_owned()
}

fn log_background_idle_close() -> String {
    info!(
        target: "core_sdk::transport::quic_client",
        "closing QUIC session after background idle grace"
    );
    "background idle shutdown".to_owned()
}

async fn send_application_ping(
    send: &mut quinn::SendStream,
    seq: u64,
    supports_zstd: bool,
) -> Option<String> {
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::Ping(proto::Ping { seq })),
    };
    let wire = match encode_envelope_async(0, Utc::now().timestamp_millis(), payload, supports_zstd)
        .await
    {
        Ok(bytes) => bytes,
        Err(err) => return Some(err.to_string()),
    };
    write_framed_envelope(send, &wire)
        .await
        .err()
        .map(|err| err.to_string())
}

async fn dispatch_inbound_envelope(decoded: DecodedEnvelope, ctx: &QuicIoLoopCtx) -> bool {
    match decoded.payload.body {
        Some(wire_payload::Body::Ping(ping)) => {
            respond_to_inbound_ping(decoded.correlation_id, ping, ctx).await;
            false
        }
        Some(wire_payload::Body::ServerDraining(draining)) => {
            let delay_ms = compute_drain_reconnect_delay_ms(
                draining.reconnect_jitter_min_ms,
                draining.reconnect_jitter_max_ms,
            );
            let _ = ctx
                .push_tx
                .send(WsPushEvent::ServerDraining {
                    reconnect_delay_ms: delay_ms,
                    shutdown_deadline_ms: draining.shutdown_deadline_ms,
                    reason: draining.reason,
                })
                .await;
            false
        }
        Some(wire_payload::Body::ForceLogout(logout)) => {
            let code = CoreErrorCode::from_proto_i32(logout.code);
            let _ = ctx
                .push_tx
                .send(WsPushEvent::ForceLogout {
                    code,
                    revoked_session_ver: logout.revoked_session_ver,
                    reason: logout.reason,
                })
                .await;
            true
        }
        Some(wire_payload::Body::ErrorFrame(err)) if decoded.correlation_id > 0 => {
            if let Some(waiter) = take_pending(&ctx.pending, decoded.correlation_id) {
                let _ = waiter.send(Err(TransportError::from_error_frame(&err)));
            }
            false
        }
        _ => {
            resolve_pending_or_push(decoded, ctx).await;
            false
        }
    }
}

async fn respond_to_inbound_ping(correlation_id: u64, ping: proto::Ping, ctx: &QuicIoLoopCtx) {
    let now_ms = Utc::now().timestamp_millis();
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::Pong(proto::Pong {
            seq: ping.seq,
            server_time_ms: now_ms,
        })),
    };
    if let Ok(wire) =
        encode_envelope_async(correlation_id, now_ms, payload, ctx.supports_zstd).await
    {
        let _ = ctx.self_outbound_tx.try_send(QuicOutboundCmd::Frame(wire));
    }
}

async fn resolve_pending_or_push(decoded: DecodedEnvelope, ctx: &QuicIoLoopCtx) {
    if decoded.correlation_id > 0
        && let Some(waiter) = take_pending(&ctx.pending, decoded.correlation_id)
    {
        let _ = waiter.send(Ok(decoded.payload));
        return;
    }
    if matches!(decoded.payload.body, Some(wire_payload::Body::Pong(_)))
        && decoded.correlation_id == 0
    {
        return;
    }
    let _ = ctx
        .push_tx
        .send(WsPushEvent::ServerPush(Box::new(decoded.payload)))
        .await;
}

fn take_pending(
    pending: &Arc<Mutex<QuicPendingMap>>,
    corr_id: u64,
) -> Option<oneshot::Sender<Result<proto::WirePayload, TransportError>>> {
    pending.lock().ok().and_then(|mut g| g.remove(&corr_id))
}

fn fail_all_pending(pending: &Arc<Mutex<QuicPendingMap>>, reason: &str) {
    if let Ok(mut guard) = pending.lock() {
        for (_, waiter) in guard.drain() {
            let _ = waiter.send(Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                reason.to_owned(),
            )));
        }
    }
}

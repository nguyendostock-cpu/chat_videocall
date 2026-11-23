//! Background binary WebSocket I/O select loop with Adaptive Heartbeat (`US-024`),
//! Ping piggybacking, `<= 5s` early NAT cut step-down, and Background zero-timer shutdown.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tracing::{info, warn};

use crate::transport::backoff::compute_drain_reconnect_delay_ms;
use crate::transport::{CoreErrorCode, TransportError};

use super::adaptive_heartbeat::{
    AdaptiveHeartbeatConfig, AdaptiveHeartbeatEngine, AdaptiveHeartbeatTracker, HeartbeatAction,
    duration_to_u64_ms,
};
use super::codec::{DecodedEnvelope, decode_envelope_async};
use super::connection::{OutboundCmd, PendingMap, WsPushEvent};
use super::heartbeat::respond_to_inbound_ping;

pub(super) struct WsIoLoopCtx {
    pub(super) self_outbound_tx: mpsc::Sender<OutboundCmd>,
    pub(super) push_tx: mpsc::Sender<WsPushEvent>,
    pub(super) pending: Arc<Mutex<PendingMap>>,
    pub(super) supports_zstd: bool,
    pub(super) heartbeat_config: AdaptiveHeartbeatConfig,
    pub(super) heartbeat_tracker: Arc<AdaptiveHeartbeatTracker>,
}

struct LoopHeartbeatState {
    origin: Instant,
    engine: AdaptiveHeartbeatEngine,
}

impl LoopHeartbeatState {
    fn new(ctx: &WsIoLoopCtx) -> Self {
        let origin = Instant::now();
        let initial_interval = ctx.heartbeat_tracker.current_interval();
        Self {
            origin,
            engine: AdaptiveHeartbeatEngine::new(initial_interval, ctx.heartbeat_config, 0),
        }
    }

    fn elapsed_ms(&self) -> u64 {
        duration_to_u64_ms(self.origin.elapsed())
    }

    fn next_deadline_instant(&self) -> Instant {
        self.origin + Duration::from_millis(self.engine.next_deadline_ms())
    }
}

pub(super) async fn run_ws_io_loop<S>(
    ws_stream: S,
    mut outbound_rx: mpsc::Receiver<OutboundCmd>,
    ctx: WsIoLoopCtx,
) where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (mut sink, mut stream) = ws_stream.split();
    let mut keepalive = LoopHeartbeatState::new(&ctx);

    let disconnect_reason = loop {
        if let Some(reason) = poll_io_step(
            &mut sink,
            &mut stream,
            &mut outbound_rx,
            &mut keepalive,
            &ctx,
        )
        .await
        {
            break reason;
        }
    };

    fail_all_pending(&ctx.pending, &disconnect_reason);
    let _ = ctx
        .push_tx
        .send(WsPushEvent::Disconnected {
            reason: disconnect_reason,
        })
        .await;
}

async fn poll_io_step<K, R>(
    sink: &mut K,
    stream: &mut R,
    outbound_rx: &mut mpsc::Receiver<OutboundCmd>,
    keepalive: &mut LoopHeartbeatState,
    ctx: &WsIoLoopCtx,
) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
    R: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let deadline = keepalive.next_deadline_instant();
    tokio::select! {
        maybe_cmd = outbound_rx.recv() => {
            handle_outbound_cmd(sink, maybe_cmd, keepalive).await
        }
        maybe_frame = stream.next() => {
            handle_inbound_ws_message(sink, maybe_frame, keepalive, ctx).await
        }
        () = sleep_until(deadline) => {
            handle_heartbeat_deadline(sink, keepalive, ctx).await
        }
    }
}

async fn handle_heartbeat_deadline<K>(
    sink: &mut K,
    keepalive: &mut LoopHeartbeatState,
    ctx: &WsIoLoopCtx,
) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let now_ms = keepalive.elapsed_ms();
    match keepalive.engine.poll(now_ms) {
        HeartbeatAction::WaitUntil { .. } => None,
        HeartbeatAction::SendPing { seq } => send_keepalive_ping(sink, seq).await,
        HeartbeatAction::EarlyNatCutTimeout { .. } => {
            log_early_nat_cut(ctx);
            close_ws_reason(sink, "heartbeat timeout").await
        }
        HeartbeatAction::ShutdownBackground => {
            log_background_idle_shutdown();
            close_ws_reason(sink, "background idle shutdown").await
        }
    }
}

fn log_early_nat_cut(ctx: &WsIoLoopCtx) {
    let stepped = ctx.heartbeat_tracker.record_early_nat_cut();
    let ms = duration_to_u64_ms(stepped);
    warn!(target: "core_sdk::transport::ws_client", next_interval_ms = ms, "early NAT cut timeout");
}

fn log_background_idle_shutdown() {
    info!(target: "core_sdk::transport::ws_client", "closing ws after background idle grace");
}

async fn close_ws_reason<K>(sink: &mut K, reason: &str) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let _ = sink.send(WsMessage::Close(None)).await;
    Some(reason.to_owned())
}

async fn send_keepalive_ping<K>(sink: &mut K, ping_seq: u64) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let payload = Bytes::copy_from_slice(&ping_seq.to_be_bytes());
    sink.send(WsMessage::Ping(payload))
        .await
        .err()
        .map(|err| format!("websocket ping error: {err}"))
}

async fn handle_outbound_cmd<K>(
    sink: &mut K,
    maybe_cmd: Option<OutboundCmd>,
    keepalive: &mut LoopHeartbeatState,
) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    match maybe_cmd {
        Some(OutboundCmd::Frame(bytes)) => {
            let err = sink
                .send(WsMessage::Binary(bytes))
                .await
                .err()
                .map(|e| format!("websocket write error: {e}"));
            if err.is_none() {
                let now_ms = keepalive.elapsed_ms();
                keepalive.engine.on_data_sent(now_ms);
            }
            err
        }
        Some(OutboundCmd::SetLifecycle {
            state,
            has_active_call,
        }) => {
            let now_ms = keepalive.elapsed_ms();
            keepalive
                .engine
                .set_lifecycle(state, has_active_call, now_ms);
            None
        }
        Some(OutboundCmd::Close) | None => {
            let _ = sink.send(WsMessage::Close(None)).await;
            Some("closed by client".to_owned())
        }
    }
}

async fn handle_inbound_ws_message<K>(
    sink: &mut K,
    maybe_frame: Option<Result<WsMessage, tokio_tungstenite::tungstenite::Error>>,
    keepalive: &mut LoopHeartbeatState,
    ctx: &WsIoLoopCtx,
) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let now_ms = keepalive.elapsed_ms();
    match maybe_frame {
        Some(Ok(WsMessage::Binary(raw))) => {
            keepalive.engine.on_data_received(now_ms);
            handle_inbound_binary(sink, raw, ctx).await
        }
        Some(Ok(WsMessage::Ping(data))) => {
            keepalive.engine.on_data_received(now_ms);
            sink.send(WsMessage::Pong(data))
                .await
                .err()
                .map(|err| format!("websocket pong error: {err}"))
        }
        Some(Ok(WsMessage::Pong(_))) => {
            keepalive.engine.on_pong_received(now_ms);
            None
        }
        Some(Ok(WsMessage::Frame(_))) => None,
        Some(Ok(WsMessage::Text(_))) => {
            let _ = sink.send(WsMessage::Close(None)).await;
            Some("unexpected text frame on binary websocket".to_owned())
        }
        Some(Ok(WsMessage::Close(frame))) => Some(frame.map_or_else(
            || "server closed websocket".to_owned(),
            |f| format!("server closed websocket ({}): {}", f.code, f.reason),
        )),
        Some(Err(err)) => Some(format!("websocket read error: {err}")),
        None => Some("websocket stream closed".to_owned()),
    }
}

async fn handle_inbound_binary<K>(sink: &mut K, raw: Bytes, ctx: &WsIoLoopCtx) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let decoded = match decode_envelope_async(raw).await {
        Ok(env) => env,
        Err(err) => {
            warn!(
                target: "core_sdk::transport::ws_client",
                error_code = err.code().as_str(),
                "closing websocket after invalid/oversized inbound frame"
            );
            let _ = sink.send(WsMessage::Close(None)).await;
            return Some(err.to_string());
        }
    };
    if dispatch_inbound_envelope(decoded, ctx).await {
        let _ = sink.send(WsMessage::Close(None)).await;
        return Some("force logout received".to_owned());
    }
    None
}

async fn dispatch_inbound_envelope(decoded: DecodedEnvelope, ctx: &WsIoLoopCtx) -> bool {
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
    let _ = push_tx
        .send(WsPushEvent::ServerDraining {
            reconnect_delay_ms: delay_ms,
            shutdown_deadline_ms: draining.shutdown_deadline_ms,
            reason: draining.reason,
        })
        .await;
}

async fn emit_force_logout(logout: proto::ForceLogout, push_tx: &mpsc::Sender<WsPushEvent>) {
    let code = CoreErrorCode::from_proto_i32(logout.code);
    warn!(
        target: "core_sdk::transport::ws_client",
        error_code = code.as_str(),
        revoked_session_ver = logout.revoked_session_ver,
        "received ForceLogout from server"
    );
    let _ = push_tx
        .send(WsPushEvent::ForceLogout {
            code,
            revoked_session_ver: logout.revoked_session_ver,
            reason: logout.reason,
        })
        .await;
}

async fn dispatch_correlated_error(corr_id: u64, err: proto::ErrorFrame, ctx: &WsIoLoopCtx) {
    if let Some(waiter) = take_pending(&ctx.pending, corr_id) {
        let _ = waiter.send(Err(TransportError::from_error_frame(&err)));
    } else {
        let _ = ctx
            .push_tx
            .send(WsPushEvent::ServerPush(Box::new(proto::WirePayload {
                body: Some(wire_payload::Body::ErrorFrame(err)),
            })))
            .await;
    }
}

async fn dispatch_payload_or_push(decoded: DecodedEnvelope, ctx: &WsIoLoopCtx) {
    if decoded.correlation_id > 0
        && let Some(waiter) = take_pending(&ctx.pending, decoded.correlation_id)
    {
        let _ = waiter.send(Ok(decoded.payload));
        return;
    }
    let _ = ctx
        .push_tx
        .send(WsPushEvent::ServerPush(Box::new(decoded.payload)))
        .await;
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

fn fail_all_pending(pending: &Arc<Mutex<PendingMap>>, reason: &str) {
    if let Ok(mut guard) = pending.lock() {
        for (_, waiter) in guard.drain() {
            let _ = waiter.send(Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                reason.to_owned(),
            )));
        }
    }
}

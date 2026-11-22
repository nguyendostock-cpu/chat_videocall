//! Background binary WebSocket I/O select loop and inbound frame dispatcher.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tracing::{info, warn};

use crate::transport::backoff::compute_drain_reconnect_delay_ms;
use crate::transport::{CoreErrorCode, TransportError};

use super::codec::{DecodedEnvelope, decode_envelope_async};
use super::connection::{OutboundCmd, PendingMap, WsPushEvent};
use super::heartbeat::respond_to_inbound_ping;

pub(super) struct WsIoLoopCtx {
    pub(super) self_outbound_tx: mpsc::Sender<OutboundCmd>,
    pub(super) push_tx: mpsc::Sender<WsPushEvent>,
    pub(super) pending: Arc<Mutex<PendingMap>>,
    pub(super) supports_zstd: bool,
    pub(super) heartbeat_interval: Duration,
}

struct KeepaliveState {
    ping_ticker: tokio::time::Interval,
    last_inbound_at: Instant,
    ping_seq: u64,
    watchdog: Duration,
}

impl KeepaliveState {
    async fn new(heartbeat_interval: Duration) -> Self {
        let heartbeat = heartbeat_interval.max(Duration::from_millis(10));
        let mut ping_ticker = interval(heartbeat);
        ping_ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        ping_ticker.tick().await;
        Self {
            ping_ticker,
            last_inbound_at: Instant::now(),
            ping_seq: 0,
            watchdog: heartbeat.saturating_mul(2),
        }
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
    let mut keepalive = KeepaliveState::new(ctx.heartbeat_interval).await;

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
    keepalive: &mut KeepaliveState,
    ctx: &WsIoLoopCtx,
) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
    R: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let deadline = keepalive.last_inbound_at + keepalive.watchdog;
    tokio::select! {
        maybe_cmd = outbound_rx.recv() => handle_outbound_cmd(sink, maybe_cmd).await,
        maybe_frame = stream.next() => {
            keepalive.last_inbound_at = Instant::now();
            handle_inbound_ws_message(sink, maybe_frame, ctx).await
        }
        _ = keepalive.ping_ticker.tick() => {
            keepalive.ping_seq = keepalive.ping_seq.wrapping_add(1);
            send_keepalive_ping(sink, keepalive.ping_seq).await
        }
        () = sleep_until(deadline) => close_on_heartbeat_timeout(sink, keepalive.watchdog).await,
    }
}

async fn close_on_heartbeat_timeout<K>(sink: &mut K, watchdog: Duration) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    warn!(
        target: "core_sdk::transport::ws_client",
        watchdog_ms = watchdog.as_millis(),
        "closing websocket after heartbeat timeout"
    );
    let _ = sink.send(WsMessage::Close(None)).await;
    Some("heartbeat timeout".to_owned())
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

async fn handle_outbound_cmd<K>(sink: &mut K, maybe_cmd: Option<OutboundCmd>) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    match maybe_cmd {
        Some(OutboundCmd::Frame(bytes)) => sink
            .send(WsMessage::Binary(bytes))
            .await
            .err()
            .map(|err| format!("websocket write error: {err}")),
        Some(OutboundCmd::Close) | None => {
            let _ = sink.send(WsMessage::Close(None)).await;
            Some("closed by client".to_owned())
        }
    }
}

async fn handle_inbound_ws_message<K>(
    sink: &mut K,
    maybe_frame: Option<Result<WsMessage, tokio_tungstenite::tungstenite::Error>>,
    ctx: &WsIoLoopCtx,
) -> Option<String>
where
    K: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    match maybe_frame {
        Some(Ok(WsMessage::Binary(raw))) => handle_inbound_binary(sink, raw, ctx).await,
        Some(Ok(WsMessage::Ping(data))) => sink
            .send(WsMessage::Pong(data))
            .await
            .err()
            .map(|err| format!("websocket pong error: {err}")),
        Some(Ok(WsMessage::Pong(_) | WsMessage::Frame(_))) => None,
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

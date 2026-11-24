//! Inbound TCP accept loop and outbound reconnecting peer publisher tasks for `ClusterBroker`.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;
use metrics::histogram;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc, watch};
use tracing::{debug, warn};

use chat_common::clock::Clock;
use chat_common::security::Redacted;

use super::cluster_wire::{
    ClusterWireFrame, decode_wire_body_at, read_framed_body, write_framed_bytes,
};
use super::in_process::InProcessBroker;

/// Maximum concurrent inbound peer TCP connections accepted per cluster node.
const MAX_INBOUND_PEER_CONNECTIONS: usize = 64;
/// Per-frame TCP write timeout to prevent a stalled peer from blocking reconnect detection.
const PEER_WRITE_TIMEOUT: Duration = Duration::from_secs(3);
/// Metric tracking inter-node fanout latency in milliseconds (`api-design.md` §3.2 H).
pub const METRIC_CLUSTER_FANOUT_LATENCY_MS: &str = "cluster_broker_fanout_latency_ms";

pub(super) struct InboundLoopContext {
    pub(super) node_id: String,
    pub(super) local: Arc<InProcessBroker>,
    pub(super) shared_secret: Option<Redacted<String>>,
    pub(super) clock: Arc<dyn Clock>,
}

pub(super) struct OutboundPeerContext {
    pub(super) peer_addr: SocketAddr,
    pub(super) initial_backoff: Duration,
    pub(super) max_backoff: Duration,
    pub(super) connected_peers: Arc<AtomicUsize>,
}

/// Accepts inbound TCP peer streams until `shutdown_rx` signals `true`.
pub(super) async fn run_accept_loop(
    listener: TcpListener,
    ctx: Arc<InboundLoopContext>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let permits = Arc::new(Semaphore::new(MAX_INBOUND_PEER_CONNECTIONS));
    while let Some(stream) = accept_next_peer(&listener, &mut shutdown_rx).await {
        spawn_inbound_peer(stream, &permits, &ctx, &shutdown_rx);
    }
}

async fn accept_next_peer(
    listener: &TcpListener,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Option<TcpStream> {
    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return None;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _remote)) => return Some(stream),
                    Err(err) => {
                        warn!(service = "sync-engine", error = %err, "cluster TCP accept failed");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        }
    }
}

fn spawn_inbound_peer(
    stream: TcpStream,
    permits: &Arc<Semaphore>,
    ctx: &Arc<InboundLoopContext>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    let Ok(permit) = Arc::clone(permits).try_acquire_owned() else {
        warn!(
            service = "sync-engine",
            "cluster inbound peer limit reached; rejecting"
        );
        return;
    };
    let peer_ctx = Arc::clone(ctx);
    let peer_shutdown = shutdown_rx.clone();
    tokio::spawn(async move {
        let _guard = permit;
        handle_inbound_peer(stream, peer_ctx, peer_shutdown).await;
    });
}

async fn handle_inbound_peer(
    mut stream: TcpStream,
    ctx: Arc<InboundLoopContext>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let _ = stream.set_nodelay(true);
    while let Some(body) = read_next_body(&mut stream, &mut shutdown_rx).await {
        dispatch_inbound_body(&body, &ctx);
    }
}

async fn read_next_body(
    stream: &mut TcpStream,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Option<Vec<u8>> {
    tokio::select! {
        changed = shutdown_rx.changed() => {
            let _ = changed;
            None
        }
        frame_res = read_framed_body(stream) => {
            match frame_res {
                Ok(maybe_body) => maybe_body,
                Err(err) => {
                    warn!(
                        service = "sync-engine",
                        error = %err.client_message(),
                        "closing malformed cluster peer stream"
                    );
                    None
                }
            }
        }
    }
}

fn dispatch_inbound_body(body: &[u8], ctx: &InboundLoopContext) {
    let now_ms = ctx.clock.now_unix_millis();
    match decode_wire_body_at(body, ctx.shared_secret.as_ref(), now_ms) {
        Ok(frame) => deliver_remote_frame(frame, ctx),
        Err(err) => {
            warn!(
                service = "sync-engine",
                error = %err.client_message(),
                "dropped invalid or unauthenticated cluster broker frame"
            );
        }
    }
}

fn deliver_remote_frame(frame: ClusterWireFrame, ctx: &InboundLoopContext) {
    if frame.origin_node_id == ctx.node_id {
        return;
    }
    let now_ms = ctx.clock.now_unix_millis();
    let latency_ms = now_ms.saturating_sub(frame.published_at_ms).max(0);
    #[allow(clippy::cast_precision_loss)]
    histogram!(METRIC_CLUSTER_FANOUT_LATENCY_MS).record(latency_ms as f64);

    let delivered =
        ctx.local
            .publish_local_with_timestamp(frame.topic, frame.event, frame.published_at_ms);
    debug!(
        service = "sync-engine",
        origin = %frame.origin_node_id,
        delivered,
        latency_ms,
        "delivered remote cluster broker frame"
    );
}

/// Maintains a persistent TCP connection to one remote peer with exponential reconnect backoff
/// and flushes frames from its bounded outbound queue.
pub(super) async fn run_outbound_peer_loop(
    ctx: OutboundPeerContext,
    mut rx: mpsc::Receiver<Bytes>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut backoff = ctx.initial_backoff;
    let mut pending: Option<Bytes> = None;

    while !*shutdown_rx.borrow() {
        if let Some(mut stream) = connect_with_shutdown(ctx.peer_addr, &mut shutdown_rx).await {
            let _ = stream.set_nodelay(true);
            backoff = ctx.initial_backoff;
            ctx.connected_peers.fetch_add(1, Ordering::AcqRel);
            pending = pump_outbound_frames(&mut stream, &mut rx, &mut shutdown_rx, pending).await;
            ctx.connected_peers.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        if *shutdown_rx.borrow() || !sleep_with_shutdown(backoff, &mut shutdown_rx).await {
            break;
        }
        backoff = next_backoff(backoff, ctx.max_backoff);
    }
}

async fn connect_with_shutdown(
    peer_addr: SocketAddr,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Option<TcpStream> {
    tokio::select! {
        _ = shutdown_rx.changed() => None,
        res = tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(peer_addr)) => {
            res.ok().and_then(Result::ok)
        }
    }
}

async fn pump_outbound_frames(
    stream: &mut TcpStream,
    rx: &mut mpsc::Receiver<Bytes>,
    shutdown_rx: &mut watch::Receiver<bool>,
    mut pending: Option<Bytes>,
) -> Option<Bytes> {
    loop {
        let frame = next_outbound_frame(rx, shutdown_rx, pending.take()).await?;
        let write_ok = tokio::time::timeout(PEER_WRITE_TIMEOUT, write_framed_bytes(stream, &frame))
            .await
            .is_ok_and(|r| r.is_ok());
        if !write_ok {
            return Some(frame);
        }
    }
}

async fn next_outbound_frame(
    rx: &mut mpsc::Receiver<Bytes>,
    shutdown_rx: &mut watch::Receiver<bool>,
    pending: Option<Bytes>,
) -> Option<Bytes> {
    if let Some(prev) = pending {
        return Some(prev);
    }
    tokio::select! {
        _ = shutdown_rx.changed() => None,
        maybe_frame = rx.recv() => maybe_frame,
    }
}

async fn sleep_with_shutdown(delay: Duration, shutdown_rx: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        changed = shutdown_rx.changed() => !(changed.is_err() || *shutdown_rx.borrow()),
        () = tokio::time::sleep(delay) => true,
    }
}

fn next_backoff(current: Duration, max_backoff: Duration) -> Duration {
    current.saturating_mul(2).min(max_backoff)
}

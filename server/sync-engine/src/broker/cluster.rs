//! Multi-node TCP framed Pub/Sub `ClusterBroker` implementing [`MessageBroker`] (`US-043`, `ADR-010`).

use std::fmt;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tracing::{debug, warn};

use chat_common::clock::{Clock, SystemClock};
use chat_common::error::AppError;
use chat_common::security::Redacted;

use super::cluster_peer::{
    InboundLoopContext, OutboundPeerContext, run_accept_loop, run_outbound_peer_loop,
};
use super::cluster_wire::{ClusterWireFrame, encode_wire_frame, require_valid_cluster_secret};
use super::domain::{
    BrokerEvent, BrokerSubscription, BrokerTopic, DEFAULT_TOPIC_CAPACITY, MessageBroker,
};
use super::in_process::InProcessBroker;

/// Default bounded per-peer outbound TCP queue capacity (never unbounded).
pub const DEFAULT_PEER_QUEUE_CAPACITY: usize = 512;
/// Minimum allowed per-peer outbound TCP queue capacity.
pub const MIN_PEER_QUEUE_CAPACITY: usize = 16;
/// Maximum allowed per-peer outbound TCP queue capacity.
pub const MAX_PEER_QUEUE_CAPACITY: usize = 4_096;
/// Default initial reconnect backoff for peer TCP links.
pub const DEFAULT_INITIAL_BACKOFF_MS: u64 = 50;
/// Default maximum reconnect backoff for peer TCP links.
pub const DEFAULT_MAX_BACKOFF_MS: u64 = 5_000;

/// Configuration for a [`ClusterBroker`] node.
#[derive(Debug, Clone)]
pub struct ClusterBrokerConfig {
    pub node_id: String,
    pub listen_addr: SocketAddr,
    pub peers: Vec<SocketAddr>,
    pub topic_capacity: usize,
    pub peer_queue_capacity: usize,
    pub shared_secret: Option<Redacted<String>>,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl ClusterBrokerConfig {
    /// Creates a config with safe production defaults for `node_id`, `listen_addr`, and `peers`.
    #[must_use]
    pub fn new(
        node_id: impl Into<String>,
        listen_addr: SocketAddr,
        peers: Vec<SocketAddr>,
    ) -> Self {
        Self {
            node_id: node_id.into(),
            listen_addr,
            peers,
            topic_capacity: DEFAULT_TOPIC_CAPACITY,
            peer_queue_capacity: DEFAULT_PEER_QUEUE_CAPACITY,
            shared_secret: None,
            initial_backoff: Duration::from_millis(DEFAULT_INITIAL_BACKOFF_MS),
            max_backoff: Duration::from_millis(DEFAULT_MAX_BACKOFF_MS),
        }
    }
}

/// Live cluster broker status exported to `/readyz` and `/admin/v1/cluster/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterBrokerStatus {
    pub node_id: String,
    pub listen_addr: String,
    pub configured_peers: usize,
    pub connected_peers: usize,
    pub active_topics: usize,
    pub dropped_outbound_frames: u64,
    pub healthy: bool,
}

/// Multi-node pure-Rust TCP framed Pub/Sub broker implementing [`MessageBroker`] (`US-043`).
pub struct ClusterBroker {
    node_id: String,
    listen_addr: SocketAddr,
    local: Arc<InProcessBroker>,
    peer_senders: Vec<mpsc::Sender<Bytes>>,
    connected_peers: Arc<AtomicUsize>,
    dropped_outbound_frames: AtomicU64,
    shared_secret: Option<Redacted<String>>,
    clock: Arc<dyn Clock>,
    shutdown_tx: watch::Sender<bool>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl fmt::Debug for ClusterBroker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClusterBroker")
            .field("node_id", &self.node_id)
            .field("listen_addr", &self.listen_addr)
            .field("configured_peers", &self.peer_senders.len())
            .field(
                "connected_peers",
                &self.connected_peers.load(Ordering::Relaxed),
            )
            .field("has_shared_secret", &self.shared_secret.is_some())
            .finish_non_exhaustive()
    }
}

impl Drop for ClusterBroker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl ClusterBroker {
    /// Binds the cluster TCP listener and starts inbound/outbound peer pub/sub loops.
    pub async fn bind(config: ClusterBrokerConfig) -> Result<Self, AppError> {
        Self::bind_with_clock(config, Arc::new(SystemClock)).await
    }

    /// Binds with an injectable [`Clock`] for deterministic timestamping and latency tests.
    pub async fn bind_with_clock(
        config: ClusterBrokerConfig,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, AppError> {
        if config.node_id.trim().is_empty() {
            return Err(AppError::InvalidInput {
                message: "cluster node_id must not be empty".to_owned(),
            });
        }
        let _ = require_valid_cluster_secret(config.shared_secret.as_ref())?;
        let listener = TcpListener::bind(config.listen_addr)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        let bound_addr = listener
            .local_addr()
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let local = Arc::new(InProcessBroker::with_clock(
            config.topic_capacity,
            Arc::clone(&clock),
        ));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let connected_peers = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::with_capacity(1 + config.peers.len());

        let inbound_ctx = Arc::new(InboundLoopContext {
            node_id: config.node_id.clone(),
            local: Arc::clone(&local),
            shared_secret: config.shared_secret.clone(),
            clock: Arc::clone(&clock),
        });
        tasks.push(tokio::spawn(run_accept_loop(
            listener,
            inbound_ctx,
            shutdown_rx.clone(),
        )));

        let peer_senders = spawn_outbound_peers(
            &config,
            bound_addr,
            &connected_peers,
            &shutdown_rx,
            &mut tasks,
        );

        Ok(Self {
            node_id: config.node_id,
            listen_addr: bound_addr,
            local,
            peer_senders,
            connected_peers,
            dropped_outbound_frames: AtomicU64::new(0),
            shared_secret: config.shared_secret,
            clock,
            shutdown_tx,
            tasks: Mutex::new(tasks),
        })
    }

    /// Returns the actual bound TCP socket address (useful when bound to port `0`).
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.listen_addr
    }

    /// Returns the cluster node identifier.
    #[must_use]
    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    /// Returns live peer connectivity and queue drop status for probes & admin CLI.
    #[must_use]
    pub fn status(&self) -> ClusterBrokerStatus {
        let configured = self.peer_senders.len();
        let connected = self.connected_peers.load(Ordering::Relaxed);
        ClusterBrokerStatus {
            node_id: self.node_id.clone(),
            listen_addr: self.listen_addr.to_string(),
            configured_peers: configured,
            connected_peers: connected,
            active_topics: self.local.active_topic_count(),
            dropped_outbound_frames: self.dropped_outbound_frames.load(Ordering::Relaxed),
            healthy: configured == 0 || connected > 0,
        }
    }

    /// Stops all inbound/outbound cluster TCP background tasks cleanly.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        if let Ok(mut guard) = self.tasks.lock() {
            for handle in guard.drain(..) {
                handle.abort();
            }
        }
    }

    fn fanout_to_peers(&self, framed: &Bytes) {
        for tx in &self.peer_senders {
            if let Err(err) = tx.try_send(framed.clone()) {
                self.dropped_outbound_frames.fetch_add(1, Ordering::Relaxed);
                warn!(
                    service = "sync-engine",
                    reason = %err,
                    "cluster peer outbound bounded queue saturated; dropped frame"
                );
            }
        }
    }
}

#[async_trait]
impl MessageBroker for ClusterBroker {
    async fn publish(&self, topic: BrokerTopic, event: BrokerEvent) -> Result<usize, AppError> {
        let now_ms = self.clock.now_unix_millis();
        let framed = if self.peer_senders.is_empty() {
            None
        } else {
            let wire = ClusterWireFrame {
                origin_node_id: self.node_id.clone(),
                published_at_ms: now_ms,
                topic,
                event: event.clone(),
            };
            Some(encode_wire_frame(&wire, self.shared_secret.as_ref())?)
        };

        let local_delivered = self
            .local
            .publish_local_with_timestamp(topic, event, now_ms);
        if let Some(bytes) = framed {
            self.fanout_to_peers(&bytes);
            debug!(
                service = "sync-engine",
                node_id = %self.node_id,
                local_delivered,
                peers = self.peer_senders.len(),
                "cluster broker published locally and queued peer fanout"
            );
        }
        Ok(local_delivered)
    }

    async fn subscribe(&self, topic: BrokerTopic) -> Result<BrokerSubscription, AppError> {
        self.local.subscribe(topic).await
    }
}

fn spawn_outbound_peers(
    config: &ClusterBrokerConfig,
    bound_addr: SocketAddr,
    connected_peers: &Arc<AtomicUsize>,
    shutdown_rx: &watch::Receiver<bool>,
    tasks: &mut Vec<JoinHandle<()>>,
) -> Vec<mpsc::Sender<Bytes>> {
    let queue_cap = config
        .peer_queue_capacity
        .clamp(MIN_PEER_QUEUE_CAPACITY, MAX_PEER_QUEUE_CAPACITY);
    let initial_backoff = config
        .initial_backoff
        .clamp(Duration::from_millis(10), Duration::from_secs(5));
    let max_backoff = config.max_backoff.max(initial_backoff);

    let mut senders = Vec::with_capacity(config.peers.len());
    for &peer_addr in &config.peers {
        if peer_addr == bound_addr {
            continue;
        }
        let (tx, rx) = mpsc::channel(queue_cap);
        senders.push(tx);
        let peer_ctx = OutboundPeerContext {
            peer_addr,
            initial_backoff,
            max_backoff,
            connected_peers: Arc::clone(connected_peers),
        };
        tasks.push(tokio::spawn(run_outbound_peer_loop(
            peer_ctx,
            rx,
            shutdown_rx.clone(),
        )));
    }
    senders
}

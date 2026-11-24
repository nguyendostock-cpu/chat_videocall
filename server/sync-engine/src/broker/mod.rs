//! `MessageBroker` trait, bounded `InProcessBroker` (GĐ1–GĐ3), and multi-node TCP Pub/Sub
//! `ClusterBroker` (GĐ4 `US-043`, `ADR-010`).

mod cluster;
mod cluster_peer;
mod cluster_wire;
mod domain;
mod in_process;

pub use cluster::{
    ClusterBroker, ClusterBrokerConfig, ClusterBrokerStatus, DEFAULT_INITIAL_BACKOFF_MS,
    DEFAULT_MAX_BACKOFF_MS, DEFAULT_PEER_QUEUE_CAPACITY, MAX_PEER_QUEUE_CAPACITY,
    MIN_PEER_QUEUE_CAPACITY,
};
pub use cluster_peer::METRIC_CLUSTER_FANOUT_LATENCY_MS;
pub use cluster_wire::MAX_CLUSTER_FRAME_BYTES;
pub use domain::{
    BrokerEvent, BrokerMessage, BrokerRecvError, BrokerSubscription, BrokerTopic,
    DEFAULT_TOPIC_CAPACITY, MAX_TOPIC_CAPACITY, MIN_TOPIC_CAPACITY, MessageBroker,
    SessionRevokedSignal,
};
pub use in_process::InProcessBroker;

#[cfg(test)]
mod cluster_tests;
#[cfg(test)]
mod tests;

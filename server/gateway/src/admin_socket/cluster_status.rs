//! Phase 4 cluster, sharding, singleflight & QUIC status reporting for `GET /admin/v1/cluster/status`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chat_sync_engine::broker::ClusterBroker;
use chat_sync_engine::coalescer::{RoomReadKey, SingleflightCoalescer};
use chat_sync_engine::sharding::{ReadReplicaSelector, ShardRouter};

use crate::modules::conversations::ConversationDetailDto;

use super::domain::serialize_ok;
use super::types::AdminClusterStatusResponse;

/// Live Phase 4 cluster, sharding, coalescer, and QUIC handles exposed on `/admin/v1/cluster/status`.
#[derive(Debug)]
pub struct AdminClusterRuntime {
    pub cluster_enabled: bool,
    pub node_id: String,
    pub cluster_broker: Option<Arc<ClusterBroker>>,
    pub shard_router: Arc<ShardRouter>,
    pub replica_selector: Arc<ReadReplicaSelector>,
    pub detail_coalescer: Arc<SingleflightCoalescer<RoomReadKey, Option<ConversationDetailDto>>>,
    pub quic_enabled: bool,
    pub quic_active_connections: Arc<AtomicUsize>,
}

impl AdminClusterRuntime {
    /// Returns `(singleflight_coalesced_requests, quic_active_connections)` for `/admin/v1/stats`.
    #[must_use]
    pub fn quick_stats(&self) -> (u64, usize) {
        (
            self.detail_coalescer.stats().coalesced_requests,
            self.quic_active_connections.load(Ordering::Relaxed),
        )
    }
}

/// Renders the JSON response for `GET /admin/v1/cluster/status`.
pub(super) fn render_cluster_status(
    runtime: Option<&AdminClusterRuntime>,
    now_ms: i64,
) -> (u16, &'static str, String) {
    let payload = if let Some(rt) = runtime {
        let sf = rt.detail_coalescer.stats();
        let shards = rt.shard_router.ranges().to_vec();
        AdminClusterStatusResponse {
            cluster_enabled: rt.cluster_enabled,
            node_id: rt.node_id.clone(),
            broker: rt.cluster_broker.as_ref().map(|b| b.status()),
            shard_count: shards.len(),
            shards,
            read_replica: rt.replica_selector.snapshot(now_ms),
            singleflight_in_flight_keys: sf.in_flight_keys,
            singleflight_total_requests: sf.total_requests,
            singleflight_leader_executions: sf.leader_executions,
            singleflight_coalesced_requests: sf.coalesced_requests,
            quic_enabled: rt.quic_enabled,
            quic_active_connections: rt.quic_active_connections.load(Ordering::Relaxed),
        }
    } else {
        let default_router = ShardRouter::single_node_default();
        let shards = default_router.ranges().to_vec();
        AdminClusterStatusResponse {
            cluster_enabled: false,
            node_id: "node-1".to_owned(),
            broker: None,
            shard_count: shards.len(),
            shards,
            read_replica: ReadReplicaSelector::primary_only("primary").snapshot(now_ms),
            singleflight_in_flight_keys: 0,
            singleflight_total_requests: 0,
            singleflight_leader_executions: 0,
            singleflight_coalesced_requests: 0,
            quic_enabled: false,
            quic_active_connections: 0,
        }
    };
    serialize_ok(&payload)
}

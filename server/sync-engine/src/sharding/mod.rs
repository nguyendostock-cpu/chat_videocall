//! Phase 4 `ShardRouter` (consistent `conversation_id` sharding) & `ReadReplicaSelector` (`US-044`).

mod replica;
mod router;

pub use replica::{
    DEFAULT_REPLICA_FAILURE_THRESHOLD, DEFAULT_REPLICA_STALE_HEALTH_MS, ReadReplicaSelector,
    ReadTarget, ReplicaEndpoint, ReplicaPoolSnapshot,
};
pub use router::{ShardRange, ShardRouter, ShardStatus, conversation_hash_slot};

/// Inclusive upper bound of the 16-bit shard hash ring (`cluster_shard_map`, `database-design.md`).
pub const SHARD_HASH_RING_MAX: u16 = u16::MAX;

/// Default single-node shard identifier compatible with GĐ1–GĐ3 deployments.
pub const DEFAULT_SHARD_ID: i16 = 0;

#[cfg(test)]
mod tests;

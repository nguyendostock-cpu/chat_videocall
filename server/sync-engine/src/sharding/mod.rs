//! Phase 4 `ShardRouter` (consistent `conversation_id` sharding) & `ReadReplicaSelector` (`US-044`).
//!
//! Pre-wired contract stub locked in `WP-32`; full implementation owned by `WP-36`.

/// Inclusive upper bound of the 16-bit shard hash ring (`cluster_shard_map`, `database-design.md`).
pub const SHARD_HASH_RING_MAX: u16 = u16::MAX;

/// Default single-node shard identifier compatible with GĐ1–GĐ3 deployments.
pub const DEFAULT_SHARD_ID: i16 = 0;

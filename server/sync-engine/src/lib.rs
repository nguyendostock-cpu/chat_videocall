//! Chat Sync Engine: `seq_id` allocation, watermark sync, TTL partition GC, tombstones & fanout.

mod sqlx_error;

pub mod broker;
pub mod coalescer;
pub mod group_fanout;
pub mod seq_allocator;
pub mod sharding;
pub mod tombstone;
pub mod ttl_gc;
pub mod watermark;

pub use sqlx_error::map_sqlx_error;

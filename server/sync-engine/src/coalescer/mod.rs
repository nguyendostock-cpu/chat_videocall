//! Phase 4 `SingleflightCoalescer` (`500 -> 1` concurrent hot-room DB query coalescing, `US-043`).
//!
//! Pre-wired contract stub locked in `WP-32`; full implementation owned by `WP-36`.

/// Default maximum concurrent waiters per in-flight coalesced key.
pub const DEFAULT_SINGLEFLIGHT_MAX_WAITERS: usize = 1_024;

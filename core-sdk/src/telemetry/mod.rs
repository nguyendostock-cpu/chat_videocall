//! Phase 4 Opt-in Zero-PII Remote Client Telemetry collector (`US-043`, `ADR-010`).
//!
//! Pre-wired contract stub locked in `WP-32`; full implementation owned by `WP-35`.

/// Current client telemetry payload schema version (`api-design.md` §3.2 H).
pub const TELEMETRY_SCHEMA_VERSION: u32 = 1;

/// Maximum events allowed per telemetry upload batch (`api-design.md` §3.2 H).
pub const MAX_TELEMETRY_BATCH_EVENTS: usize = 50;

/// Remote client telemetry is strictly opt-in (`false` by default).
pub const DEFAULT_TELEMETRY_OPT_IN: bool = false;

//! Multi-region Geo-SFU / TURN `RegionMediaDirectory` with `CPU/core <= 70%` guard and
//! automatic region failover within `<= 30s` (`US-044`, `ADR-010`, `WP-36`).

mod directory;

pub use directory::{
    DEFAULT_FAILOVER_TIMEOUT_SECS, DEFAULT_MAX_SFU_CPU_PCT, DEFAULT_REGION_FAILURE_THRESHOLD,
    METRIC_REGION_FAILOVER_TOTAL, RegionEndpoint, RegionHealthStatus, RegionMediaDirectory,
    RegionRoutingPolicy, RegionSelection, validate_region_code,
};

#[cfg(test)]
mod tests;

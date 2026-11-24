//! `WeChat` Mars Smart Heartbeat (`US-045` AC#2–#3, `ADR-010` §5):
//! Per-`network_profile_key` adaptive probe learning (`45s..300s`), immediate safe `30s` fallback
//! on network switch or probe failure, Ping piggybacking, and mobile background zero-timer shutdown.

mod config;
mod engine;
mod profile;

pub use config::{
    MARS_INITIAL_PROBE_SECS, MARS_MAX_INTERVAL_SECS, MARS_MAX_TRACKED_PROFILES,
    MARS_SAFE_FALLBACK_SECS, ProfileHeartbeatSnapshot, SmartHeartbeatConfig, SmartHeartbeatPhase,
};
pub use engine::{SmartHeartbeatAction, SmartHeartbeatEngine};
pub use profile::SmartHeartbeatTracker;

#[cfg(test)]
mod tests;

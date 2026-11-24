//! Core Geo-SFU / TURN selection, healthcheck tracking, and `<= 30s` failover (`US-044`).

use std::collections::BTreeMap;
use std::sync::RwLock;

use metrics::counter;
use serde::{Deserialize, Serialize};
use tracing::warn;

use chat_common::config_phase4::{
    DEFAULT_MEDIA_FAILOVER_TIMEOUT_SECS, DEFAULT_MEDIA_LOCAL_REGION, DEFAULT_MEDIA_MAX_SFU_CPU_PCT,
    RegionMediaConfig,
};

use crate::backend::SfuError;

/// Default maximum failover detection window in seconds (`<= 30s`, `US-044`).
pub const DEFAULT_FAILOVER_TIMEOUT_SECS: u64 = DEFAULT_MEDIA_FAILOVER_TIMEOUT_SECS;
/// Default SFU per-core CPU ceiling before steering traffic to another region (`<= 70%`).
pub const DEFAULT_MAX_SFU_CPU_PCT: u8 = DEFAULT_MEDIA_MAX_SFU_CPU_PCT;
/// Default consecutive failed health probes before marking a region `Unhealthy`.
pub const DEFAULT_REGION_FAILURE_THRESHOLD: u32 = 2;
/// `OpenMetrics` counter emitted whenever traffic fails over to a backup region (`api-design.md`).
pub const METRIC_REGION_FAILOVER_TOTAL: &str = "region_failover_total";

/// Operational health state aligned with `media_region_endpoints.health_status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RegionHealthStatus {
    Healthy,
    Degraded,
    Unhealthy,
    Draining,
}

/// Multi-region SFU/TURN edge descriptor tracked by [`RegionMediaDirectory`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionEndpoint {
    pub region_code: String,
    pub display_name: String,
    pub sfu_signaling_endpoint: String,
    pub turn_urls: Vec<String>,
    pub priority_weight: u16,
    pub rtt_ms: u32,
    pub health_status: RegionHealthStatus,
    pub cpu_core_pct: u8,
    pub active_rooms: u32,
    pub last_heartbeat_unix_secs: i64,
    pub consecutive_failures: u32,
}

/// Routing policy bounds for [`RegionMediaDirectory`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionRoutingPolicy {
    pub local_region: String,
    pub max_sfu_cpu_pct: u8,
    pub failover_timeout_secs: u64,
    pub failure_threshold: u32,
}

impl Default for RegionRoutingPolicy {
    fn default() -> Self {
        Self {
            local_region: DEFAULT_MEDIA_LOCAL_REGION.to_owned(),
            max_sfu_cpu_pct: DEFAULT_MAX_SFU_CPU_PCT,
            failover_timeout_secs: DEFAULT_FAILOVER_TIMEOUT_SECS,
            failure_threshold: DEFAULT_REGION_FAILURE_THRESHOLD,
        }
    }
}

impl From<&RegionMediaConfig> for RegionRoutingPolicy {
    fn from(cfg: &RegionMediaConfig) -> Self {
        Self {
            local_region: cfg.local_region.clone(),
            max_sfu_cpu_pct: cfg.max_sfu_cpu_pct.clamp(10, 95),
            failover_timeout_secs: cfg
                .failover_timeout_secs
                .clamp(5, DEFAULT_FAILOVER_TIMEOUT_SECS),
            failure_threshold: DEFAULT_REGION_FAILURE_THRESHOLD,
        }
    }
}

/// Geo-routing decision returned for `/api/v1/calls/ice-servers` and `/sfu-token`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionSelection {
    pub selected: RegionEndpoint,
    pub failover_applied: bool,
    pub fallback_regions: Vec<RegionEndpoint>,
}

/// Validates a region identifier against `^[a-z0-9-]{2,32}$`.
pub fn validate_region_code(code: &str) -> Result<(), SfuError> {
    let valid_len = (2..=32).contains(&code.len());
    let valid_chars = code
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !valid_len || !valid_chars {
        return Err(SfuError::InvalidInput {
            message: "region_code must match ^[a-z0-9-]{2,32}$".to_owned(),
        });
    }
    Ok(())
}

/// Thread-safe multi-region SFU/TURN edge directory with latency + CPU routing and `<= 30s`
/// healthcheck failover (`US-044`).
#[derive(Debug)]
pub struct RegionMediaDirectory {
    policy: RegionRoutingPolicy,
    regions: RwLock<BTreeMap<String, RegionEndpoint>>,
}

impl RegionMediaDirectory {
    /// Creates an empty directory governed by `policy`.
    pub fn new(policy: RegionRoutingPolicy) -> Result<Self, SfuError> {
        validate_region_code(&policy.local_region)?;
        let normalized = RegionRoutingPolicy {
            local_region: policy.local_region,
            max_sfu_cpu_pct: policy.max_sfu_cpu_pct.clamp(10, 95),
            failover_timeout_secs: policy
                .failover_timeout_secs
                .clamp(5, DEFAULT_FAILOVER_TIMEOUT_SECS),
            failure_threshold: policy.failure_threshold.max(1),
        };
        Ok(Self {
            policy: normalized,
            regions: RwLock::new(BTreeMap::new()),
        })
    }

    /// Inserts or updates a region endpoint descriptor.
    pub fn upsert_region(&self, endpoint: RegionEndpoint) -> Result<(), SfuError> {
        validate_region_code(&endpoint.region_code)?;
        if endpoint.sfu_signaling_endpoint.trim().is_empty() {
            return Err(SfuError::InvalidInput {
                message: "sfu_signaling_endpoint must not be empty".to_owned(),
            });
        }
        if endpoint.cpu_core_pct > 100 {
            return Err(SfuError::InvalidInput {
                message: "cpu_core_pct must be within 0..=100".to_owned(),
            });
        }
        let mut guard = match self.regions.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.insert(endpoint.region_code.clone(), endpoint);
        Ok(())
    }

    /// Selects the lowest-latency healthy region (`CPU/core <= max_sfu_cpu_pct`, fresh heartbeat
    /// within `failover_timeout_secs <= 30s`), failing over automatically when the requested or
    /// local region is unhealthy/overloaded.
    pub fn select_region(
        &self,
        preferred_region: Option<&str>,
        now_unix_secs: i64,
    ) -> Result<RegionSelection, SfuError> {
        let requested = match preferred_region.map(str::trim) {
            None | Some("" | "auto") => None,
            Some(code) => {
                validate_region_code(code)?;
                Some(code)
            }
        };

        let guard = match self.regions.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };

        let mut eligible: Vec<RegionEndpoint> = guard
            .values()
            .filter(|ep| self.is_eligible(ep, now_unix_secs))
            .cloned()
            .collect();

        if eligible.is_empty() {
            return Err(SfuError::BackendUnavailable {
                reason: "no healthy SFU/TURN media region available".to_owned(),
            });
        }

        eligible.sort_by(|a, b| {
            a.rtt_ms
                .cmp(&b.rtt_ms)
                .then_with(|| a.cpu_core_pct.cmp(&b.cpu_core_pct))
                .then_with(|| a.priority_weight.cmp(&b.priority_weight))
                .then_with(|| a.region_code.cmp(&b.region_code))
        });

        let (selected, failover_applied) = if let Some(pref_code) = requested {
            if let Some(pos) = eligible.iter().position(|ep| ep.region_code == pref_code) {
                (eligible.remove(pos), false)
            } else {
                let best = eligible.remove(0);
                record_failover(pref_code, &best.region_code);
                (best, true)
            }
        } else {
            let local_failed = guard
                .get(&self.policy.local_region)
                .is_some_and(|ep| !self.is_eligible(ep, now_unix_secs));
            let best = eligible.remove(0);
            if local_failed {
                record_failover(&self.policy.local_region, &best.region_code);
            }
            (best, local_failed)
        };

        Ok(RegionSelection {
            selected,
            failover_applied,
            fallback_regions: eligible,
        })
    }

    /// Updates live health metrics from an edge SFU/TURN heartbeat.
    pub fn record_heartbeat(
        &self,
        region_code: &str,
        cpu_core_pct: u8,
        active_rooms: u32,
        rtt_ms: u32,
        now_unix_secs: i64,
    ) -> Result<(), SfuError> {
        let mut guard = match self.regions.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(ep) = guard.get_mut(region_code) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown media region '{region_code}'"),
            });
        };
        ep.cpu_core_pct = cpu_core_pct.min(100);
        ep.active_rooms = active_rooms;
        ep.rtt_ms = rtt_ms;
        ep.last_heartbeat_unix_secs = now_unix_secs;
        ep.consecutive_failures = 0;
        if ep.health_status != RegionHealthStatus::Draining {
            ep.health_status = if ep.cpu_core_pct > self.policy.max_sfu_cpu_pct {
                RegionHealthStatus::Degraded
            } else {
                RegionHealthStatus::Healthy
            };
        }
        Ok(())
    }

    /// Records a failed healthcheck probe; marks the region `Unhealthy` once threshold is reached.
    pub fn record_healthcheck_failure(
        &self,
        region_code: &str,
        now_unix_secs: i64,
    ) -> Result<RegionHealthStatus, SfuError> {
        let mut guard = match self.regions.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(ep) = guard.get_mut(region_code) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown media region '{region_code}'"),
            });
        };
        ep.consecutive_failures = ep.consecutive_failures.saturating_add(1);
        ep.last_heartbeat_unix_secs = now_unix_secs;
        if ep.consecutive_failures >= self.policy.failure_threshold {
            ep.health_status = RegionHealthStatus::Unhealthy;
        }
        Ok(ep.health_status)
    }

    /// Marks regions whose heartbeat age exceeds `failover_timeout_secs` (`<= 30s`) as `Unhealthy`.
    pub fn evaluate_health_timeouts(&self, now_unix_secs: i64) -> Vec<String> {
        let mut guard = match self.regions.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let timeout_i64 = i64::try_from(self.policy.failover_timeout_secs).unwrap_or(30);
        let mut timed_out = Vec::new();
        for ep in guard.values_mut() {
            let age = now_unix_secs.saturating_sub(ep.last_heartbeat_unix_secs);
            if age > timeout_i64 && ep.health_status != RegionHealthStatus::Unhealthy {
                ep.health_status = RegionHealthStatus::Unhealthy;
                timed_out.push(ep.region_code.clone());
            }
        }
        timed_out
    }

    /// Explicitly updates a region's operational status (e.g., `Draining` for rolling deploy).
    pub fn mark_region_status(
        &self,
        region_code: &str,
        status: RegionHealthStatus,
    ) -> Result<(), SfuError> {
        let mut guard = match self.regions.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(ep) = guard.get_mut(region_code) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown media region '{region_code}'"),
            });
        };
        ep.health_status = status;
        Ok(())
    }

    /// Lists all registered regions in deterministic `region_code` order.
    #[must_use]
    pub fn list_regions(&self) -> Vec<RegionEndpoint> {
        let guard = match self.regions.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.values().cloned().collect()
    }

    const fn is_eligible(&self, ep: &RegionEndpoint, now_unix_secs: i64) -> bool {
        let timeout_i64 = if self.policy.failover_timeout_secs > i64::MAX as u64 {
            i64::MAX
        } else {
            #[allow(clippy::cast_possible_wrap)]
            {
                self.policy.failover_timeout_secs as i64
            }
        };
        let age = now_unix_secs.saturating_sub(ep.last_heartbeat_unix_secs);
        matches!(ep.health_status, RegionHealthStatus::Healthy)
            && ep.cpu_core_pct <= self.policy.max_sfu_cpu_pct
            && ep.consecutive_failures < self.policy.failure_threshold
            && age <= timeout_i64
    }
}

fn record_failover(from_region: &str, to_region: &str) {
    counter!(METRIC_REGION_FAILOVER_TOTAL).increment(1);
    warn!(
        target: "chat_sfu_node::region",
        from_region,
        to_region,
        "failing over SFU/TURN traffic to healthy backup region"
    );
}

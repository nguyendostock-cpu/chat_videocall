//! Health-aware `ReadReplicaSelector` with smooth fallback to `primary` (`US-044`).

use std::sync::RwLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};
use tracing::warn;

use chat_common::config_phase4::DEFAULT_MAX_REPLICA_LAG_MS;

/// Default consecutive replica errors before steering reads back to primary.
pub const DEFAULT_REPLICA_FAILURE_THRESHOLD: u32 = 2;
/// Default healthcheck freshness window in milliseconds (30s).
pub const DEFAULT_REPLICA_STALE_HEALTH_MS: i64 = 30_000;

/// Selected `PostgreSQL` target for a read query (`ReadReplicaSelector`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum ReadTarget {
    /// Routed to the shard's primary database (single-node or replica fallback).
    Primary {
        dsn_key: String,
        fallback_reason: Option<String>,
    },
    /// Routed to a healthy, within-lag read replica.
    Replica { dsn_key: String, lag_ms: u64 },
}

impl ReadTarget {
    /// Returns the selected DSN key (never a raw password/URL).
    #[must_use]
    pub fn dsn_key(&self) -> &str {
        match self {
            Self::Primary { dsn_key, .. } | Self::Replica { dsn_key, .. } => dsn_key,
        }
    }

    /// Returns `true` when routed to a read replica rather than primary.
    #[must_use]
    pub const fn is_replica(&self) -> bool {
        matches!(self, Self::Replica { .. })
    }
}

/// Health and replication lag state tracked for one read replica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplicaEndpoint {
    pub dsn_key: String,
    pub healthy: bool,
    pub lag_ms: u64,
    pub consecutive_failures: u32,
    pub last_checked_ms: i64,
}

/// Snapshot exported to `/admin/v1/cluster/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplicaPoolSnapshot {
    pub primary_dsn_key: String,
    pub max_lag_ms: u64,
    pub healthy_replicas: usize,
    pub replicas: Vec<ReplicaEndpoint>,
}

/// Health-checked round-robin read-replica selector with automatic primary fallback (`US-044`).
#[derive(Debug)]
pub struct ReadReplicaSelector {
    primary_dsn_key: String,
    max_lag_ms: u64,
    failure_threshold: u32,
    stale_health_ms: i64,
    replicas: RwLock<Vec<ReplicaEndpoint>>,
    rr_cursor: AtomicUsize,
}

impl ReadReplicaSelector {
    /// Creates a selector for `primary_dsn_key` and initial `replica_dsn_keys`.
    #[must_use]
    pub fn new(
        primary_dsn_key: impl Into<String>,
        replica_dsn_keys: Vec<String>,
        max_lag_ms: u64,
        now_ms: i64,
    ) -> Self {
        let replicas = replica_dsn_keys
            .into_iter()
            .filter(|k| !k.trim().is_empty())
            .map(|dsn_key| ReplicaEndpoint {
                dsn_key,
                healthy: true,
                lag_ms: 0,
                consecutive_failures: 0,
                last_checked_ms: now_ms,
            })
            .collect();
        Self {
            primary_dsn_key: primary_dsn_key.into(),
            max_lag_ms: max_lag_ms.max(1),
            failure_threshold: DEFAULT_REPLICA_FAILURE_THRESHOLD,
            stale_health_ms: DEFAULT_REPLICA_STALE_HEALTH_MS,
            replicas: RwLock::new(replicas),
            rr_cursor: AtomicUsize::new(0),
        }
    }

    /// Creates a single-node selector with no replicas (always routes cleanly to `"primary"`).
    #[must_use]
    pub fn primary_only(primary_dsn_key: impl Into<String>) -> Self {
        Self::new(primary_dsn_key, Vec::new(), DEFAULT_MAX_REPLICA_LAG_MS, 0)
    }

    /// Overrides the stale healthcheck threshold in milliseconds.
    #[must_use]
    pub const fn with_stale_health_ms(mut self, stale_health_ms: i64) -> Self {
        self.stale_health_ms = stale_health_ms;
        self
    }

    /// Selects a healthy, within-lag replica via round-robin, or smoothly falls back to `primary`.
    #[must_use]
    pub fn select_read_target(&self, now_ms: i64) -> ReadTarget {
        let guard = match self.replicas.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.is_empty() {
            return ReadTarget::Primary {
                dsn_key: self.primary_dsn_key.clone(),
                fallback_reason: None,
            };
        }

        let eligible: Vec<&ReplicaEndpoint> = guard
            .iter()
            .filter(|ep| self.is_eligible(ep, now_ms))
            .collect();

        if eligible.is_empty() {
            return ReadTarget::Primary {
                dsn_key: self.primary_dsn_key.clone(),
                fallback_reason: Some("no_healthy_within_lag_replica".to_owned()),
            };
        }

        let pick_idx = self.rr_cursor.fetch_add(1, Ordering::Relaxed) % eligible.len();
        if let Some(chosen) = eligible.get(pick_idx) {
            ReadTarget::Replica {
                dsn_key: chosen.dsn_key.clone(),
                lag_ms: chosen.lag_ms,
            }
        } else {
            ReadTarget::Primary {
                dsn_key: self.primary_dsn_key.clone(),
                fallback_reason: Some("selector_empty".to_owned()),
            }
        }
    }

    /// Updates health and replication lag from a background healthcheck probe.
    pub fn report_health(&self, dsn_key: &str, healthy: bool, lag_ms: u64, now_ms: i64) {
        let mut guard = match self.replicas.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(ep) = guard.iter_mut().find(|r| r.dsn_key == dsn_key) {
            ep.healthy = healthy;
            ep.lag_ms = lag_ms;
            ep.last_checked_ms = now_ms;
            if healthy {
                ep.consecutive_failures = 0;
            }
        }
    }

    /// Records a runtime query failure against a replica; trips unhealthy at threshold.
    pub fn record_query_failure(&self, dsn_key: &str, now_ms: i64) {
        let mut guard = match self.replicas.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(ep) = guard.iter_mut().find(|r| r.dsn_key == dsn_key) {
            ep.consecutive_failures = ep.consecutive_failures.saturating_add(1);
            ep.last_checked_ms = now_ms;
            if ep.consecutive_failures >= self.failure_threshold {
                ep.healthy = false;
                warn!(
                    service = "sync-engine",
                    replica_key = %ep.dsn_key,
                    failures = ep.consecutive_failures,
                    "read replica marked unhealthy; falling back to primary"
                );
            }
        }
    }

    /// Records a successful replica query, resetting failure streaks and updating lag.
    pub fn record_query_success(&self, dsn_key: &str, lag_ms: u64, now_ms: i64) {
        self.report_health(dsn_key, true, lag_ms, now_ms);
    }

    /// Returns a point-in-time snapshot of all replicas for `/admin/v1/cluster/status`.
    #[must_use]
    pub fn snapshot(&self, now_ms: i64) -> ReplicaPoolSnapshot {
        let guard = match self.replicas.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let healthy_replicas = guard
            .iter()
            .filter(|ep| self.is_eligible(ep, now_ms))
            .count();
        ReplicaPoolSnapshot {
            primary_dsn_key: self.primary_dsn_key.clone(),
            max_lag_ms: self.max_lag_ms,
            healthy_replicas,
            replicas: guard.clone(),
        }
    }

    const fn is_eligible(&self, ep: &ReplicaEndpoint, now_ms: i64) -> bool {
        let age_ms = now_ms.saturating_sub(ep.last_checked_ms);
        ep.healthy
            && ep.lag_ms <= self.max_lag_ms
            && ep.consecutive_failures < self.failure_threshold
            && age_ms <= self.stale_health_ms
    }
}

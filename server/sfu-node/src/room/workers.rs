//! Worker pool management (`1..=4`, default `2`) and `ReconnectMedia` restart recovery (`ADR-009`).

use rand::RngExt as _;
use serde::{Deserialize, Serialize};

use crate::backend::SfuError;

use super::DEFAULT_RECONNECT_MAX_JITTER_MS;

/// Minimum supported SFU media workers per node.
pub const MIN_SFU_WORKERS: usize = 1;
/// Default SFU media workers per 4 GB VPS node (`ADR-009`).
pub const DEFAULT_SFU_WORKERS: usize = 2;
/// Maximum supported SFU media workers per node.
pub const MAX_SFU_WORKERS: usize = 4;
/// Canonical `ReconnectMedia.reason` emitted on worker restart (`proto/v1/signaling.proto`).
pub const RECONNECT_REASON_WORKER_RESTART: &str = "SFU_WORKER_RESTART";

/// Runtime state of a single SFU media worker slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerSlot {
    pub worker_id: usize,
    pub active_rooms: usize,
    pub healthy: bool,
    pub restart_count: u64,
}

/// Notification payload mapped 1:1 to `chat.v1.ReconnectMedia` (`jitter_ms <= 2500`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconnectMediaNotice {
    pub room_id: String,
    pub jitter_ms: u32,
    pub reason: String,
}

/// Least-loaded SFU worker pool (`1..=4` workers).
#[derive(Debug, Clone)]
pub struct WorkerPool {
    workers: Vec<WorkerSlot>,
}

impl WorkerPool {
    /// Initializes a pool with `worker_count` healthy workers (`1..=4`).
    pub fn new(worker_count: usize) -> Result<Self, SfuError> {
        if !(MIN_SFU_WORKERS..=MAX_SFU_WORKERS).contains(&worker_count) {
            return Err(SfuError::InvalidInput {
                message: format!(
                    "worker_count must be within {MIN_SFU_WORKERS}..={MAX_SFU_WORKERS}, got {worker_count}"
                ),
            });
        }
        let workers = (0..worker_count)
            .map(|worker_id| WorkerSlot {
                worker_id,
                active_rooms: 0,
                healthy: true,
                restart_count: 0,
            })
            .collect();
        Ok(Self { workers })
    }

    /// Assigns the least-loaded healthy worker slot to a new room.
    pub fn assign_least_loaded(&mut self) -> Result<usize, SfuError> {
        let Some(chosen) = self
            .workers
            .iter_mut()
            .filter(|w| w.healthy)
            .min_by_key(|w| (w.active_rooms, w.worker_id))
        else {
            return Err(SfuError::BackendUnavailable {
                reason: "no healthy SFU workers available".to_owned(),
            });
        };
        chosen.active_rooms += 1;
        Ok(chosen.worker_id)
    }

    /// Decrements active room load when a room closes or is reaped.
    pub fn release_room(&mut self, worker_id: usize) {
        if let Some(worker) = self.workers.get_mut(worker_id) {
            worker.active_rooms = worker.active_rooms.saturating_sub(1);
        }
    }

    /// Transitions a worker into restarting state prior to recovery.
    pub fn mark_restarting(&mut self, worker_id: usize) -> Result<(), SfuError> {
        let Some(worker) = self.workers.get_mut(worker_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown SFU worker_id {worker_id}"),
            });
        };
        worker.healthy = false;
        worker.restart_count += 1;
        Ok(())
    }

    /// Restores a restarted worker back to healthy service.
    pub fn complete_restart(&mut self, worker_id: usize) -> Result<(), SfuError> {
        let Some(worker) = self.workers.get_mut(worker_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown SFU worker_id {worker_id}"),
            });
        };
        worker.healthy = true;
        Ok(())
    }

    /// Returns total configured worker count.
    #[must_use]
    pub const fn total_workers(&self) -> usize {
        self.workers.len()
    }

    /// Returns number of currently healthy workers.
    #[must_use]
    pub fn healthy_workers(&self) -> usize {
        self.workers.iter().filter(|w| w.healthy).count()
    }

    /// Returns snapshot of a specific worker slot.
    #[must_use]
    pub fn slot(&self, worker_id: usize) -> Option<WorkerSlot> {
        self.workers.get(worker_id).copied()
    }

    /// Generates jittered `ReconnectMediaNotice` items (`jitter_ms <= 2500`) for impacted rooms.
    #[must_use]
    pub fn build_reconnect_notices(
        room_ids: &[String],
        max_jitter_ms: u32,
    ) -> Vec<ReconnectMediaNotice> {
        let bounded_jitter = max_jitter_ms.min(DEFAULT_RECONNECT_MAX_JITTER_MS);
        let mut rng = rand::rng();
        room_ids
            .iter()
            .map(|room_id| ReconnectMediaNotice {
                room_id: room_id.clone(),
                jitter_ms: rng.random_range(0..=bounded_jitter),
                reason: RECONNECT_REASON_WORKER_RESTART.to_owned(),
            })
            .collect()
    }
}

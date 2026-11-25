//! Synchronization state and interruptible sleep guard for the WebSocket reconnect supervisor.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use tokio::sync::{Notify, watch};

use crate::transport::{AdaptiveHeartbeatConfig, BackoffConfig};

/// Shared synchronization state preventing overlapping WS reconnect supervisor loops.
pub(super) struct WsSupervisorState {
    running: AtomicBool,
    wake: Notify,
    reset_backoff: AtomicBool,
    pending_drain_delay_ms: AtomicU64,
    last_remote_sync_ms: AtomicI64,
    hydrating_convs: Mutex<HashSet<String>>,
    backoff_config: RwLock<BackoffConfig>,
    heartbeat_override: RwLock<Option<AdaptiveHeartbeatConfig>>,
}

impl WsSupervisorState {
    #[must_use]
    pub(super) fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            wake: Notify::new(),
            reset_backoff: AtomicBool::new(false),
            pending_drain_delay_ms: AtomicU64::new(0),
            last_remote_sync_ms: AtomicI64::new(0),
            hydrating_convs: Mutex::new(HashSet::new()),
            backoff_config: RwLock::new(BackoffConfig::default()),
            heartbeat_override: RwLock::new(None),
        }
    }

    pub(super) fn wake(&self) {
        self.wake.notify_one();
    }

    pub(super) fn try_start(&self) -> bool {
        self.running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(super) const fn run_guard(&self) -> SupervisorRunGuard<'_> {
        SupervisorRunGuard(&self.running)
    }

    pub(super) fn request_backoff_reset(&self) {
        self.reset_backoff.store(true, Ordering::Release);
    }

    pub(super) fn take_backoff_reset(&self) -> bool {
        self.reset_backoff.swap(false, Ordering::AcqRel)
    }

    pub(super) fn set_drain_delay_ms(&self, delay_ms: u64) {
        self.pending_drain_delay_ms
            .store(delay_ms, Ordering::Release);
    }

    pub(super) fn take_drain_delay_ms(&self) -> u64 {
        self.pending_drain_delay_ms.swap(0, Ordering::AcqRel)
    }

    pub(super) fn backoff_config(&self) -> BackoffConfig {
        self.backoff_config
            .read()
            .map_or_else(|_| BackoffConfig::default(), |guard| *guard)
    }

    pub(super) fn heartbeat_override(&self) -> Option<AdaptiveHeartbeatConfig> {
        self.heartbeat_override.read().ok().and_then(|g| *g)
    }

    pub(super) async fn sleep_interruptible(
        &self,
        delay: Duration,
        shutdown_rx: &mut watch::Receiver<bool>,
    ) {
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            () = self.wake.notified() => {}
            _ = shutdown_rx.changed() => {}
        }
    }

    pub(super) fn try_claim_remote_sync(&self, now_ms: i64, cooldown_ms: i64) -> bool {
        let prev = self.last_remote_sync_ms.load(Ordering::Acquire);
        if now_ms.saturating_sub(prev) < cooldown_ms {
            return false;
        }
        self.last_remote_sync_ms
            .compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(super) fn record_remote_sync_now(&self, now_ms: i64) {
        self.last_remote_sync_ms.store(now_ms, Ordering::Release);
    }

    pub(super) fn try_begin_hydrating(&self, conv_id: &str) -> bool {
        let Ok(mut set) = self.hydrating_convs.lock() else {
            return false;
        };
        set.insert(conv_id.to_owned())
    }

    pub(super) fn finish_hydrating(&self, conv_id: &str) {
        if let Ok(mut set) = self.hydrating_convs.lock() {
            set.remove(conv_id);
        }
    }

    #[cfg(test)]
    pub(super) fn set_backoff_override(&self, cfg: BackoffConfig) {
        if let Ok(mut guard) = self.backoff_config.write() {
            *guard = cfg;
        }
    }

    #[cfg(test)]
    pub(super) fn set_heartbeat_override(&self, cfg: AdaptiveHeartbeatConfig) {
        if let Ok(mut guard) = self.heartbeat_override.write() {
            *guard = Some(cfg);
        }
    }
}

pub(super) struct SupervisorRunGuard<'a>(&'a AtomicBool);

impl Drop for SupervisorRunGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

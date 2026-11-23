//! Synchronization state and interruptible sleep guard for the WebSocket reconnect supervisor.

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::{Notify, watch};

use crate::transport::{AdaptiveHeartbeatConfig, BackoffConfig};

/// Shared synchronization state preventing overlapping WS reconnect supervisor loops.
pub(super) struct WsSupervisorState {
    running: AtomicBool,
    wake: Notify,
    reset_backoff: AtomicBool,
    pending_drain_delay_ms: AtomicU64,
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

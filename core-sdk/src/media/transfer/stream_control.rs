//! Cancellation registry and throttled progress helpers for [`super::stream_io`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::watch;

pub(super) const PROGRESS_MIN_DELTA_BYTES: u64 = 128 * 1024;
pub(super) const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(100);

/// Thread-safe cancellation registry backed purely by `tokio::sync::watch` (`0` extra crates).
#[derive(Debug, Default, Clone)]
pub(super) struct TransferCancelRegistry {
    tokens: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
}

impl TransferCancelRegistry {
    pub(super) fn register(&self, id: &str) -> (watch::Receiver<bool>, TransferCancelGuard) {
        let (tx, rx) = watch::channel(false);
        if let Ok(mut guard) = self.tokens.lock() {
            guard.insert(id.to_owned(), tx);
        }
        (
            rx,
            TransferCancelGuard {
                registry: self.clone(),
                transfer_id: id.to_owned(),
            },
        )
    }

    pub(super) fn cancel(&self, id: &str) -> bool {
        let Ok(guard) = self.tokens.lock() else {
            return false;
        };
        guard.get(id).is_some_and(|tx| {
            let _ = tx.send(true);
            true
        })
    }

    fn unregister(&self, id: &str) {
        if let Ok(mut guard) = self.tokens.lock() {
            guard.remove(id);
        }
    }
}

pub(super) struct TransferCancelGuard {
    registry: TransferCancelRegistry,
    transfer_id: String,
}

impl Drop for TransferCancelGuard {
    fn drop(&mut self) {
        self.registry.unregister(&self.transfer_id);
    }
}

pub(super) struct ProgressThrottle {
    last_bytes: u64,
    last_emit: Instant,
}

impl ProgressThrottle {
    pub(super) fn new() -> Self {
        Self {
            last_bytes: 0,
            last_emit: Instant::now(),
        }
    }

    pub(super) fn should_emit(&mut self, transferred: u64, total: u64) -> bool {
        let now = Instant::now();
        let hit = (total > 0 && transferred >= total)
            || transferred.saturating_sub(self.last_bytes) >= PROGRESS_MIN_DELTA_BYTES
            || now.duration_since(self.last_emit) >= PROGRESS_MIN_INTERVAL;
        if hit {
            self.last_bytes = transferred;
            self.last_emit = now;
        }
        hit
    }
}

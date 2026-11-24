//! Phase 4 `SingleflightCoalescer` (`500 -> 1` concurrent hot-room DB query coalescing, `US-043`).
//!
//! Coalesces concurrent in-flight snapshot/delta reads keyed by
//! `(conversation_id, epoch, from_seq, limit)` into a single database execution and releases the
//! key immediately upon completion, timeout, or cancellation so subsequent reads never serve stale
//! data and memory remains strictly bounded.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use metrics::counter;
use tokio::sync::watch;
use uuid::Uuid;

use chat_common::error::{AppError, ErrorCode};

/// Default maximum concurrent waiters per in-flight coalesced key.
pub const DEFAULT_SINGLEFLIGHT_MAX_WAITERS: usize = 1_024;
/// Default maximum concurrent distinct in-flight keys tracked by one coalescer.
pub const DEFAULT_SINGLEFLIGHT_MAX_KEYS: usize = 8_192;
/// Default leader/follower timeout in milliseconds.
pub const DEFAULT_SINGLEFLIGHT_TIMEOUT_MS: u64 = 5_000;
/// `OpenMetrics` counter emitted when a request piggybacks on an in-flight leader (`api-design.md`).
pub const METRIC_SINGLEFLIGHT_COALESCED_TOTAL: &str = "singleflight_coalesced_requests_total";

/// Canonical singleflight key for hot-room snapshot/delta reads (`US-043`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RoomReadKey {
    pub conversation_id: Uuid,
    pub epoch: i32,
    pub from_seq: i64,
    pub limit: i64,
}

/// Configuration bounds for [`SingleflightCoalescer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SingleflightConfig {
    pub max_waiters_per_key: usize,
    pub max_in_flight_keys: usize,
    pub timeout: Duration,
}

impl Default for SingleflightConfig {
    fn default() -> Self {
        Self {
            max_waiters_per_key: DEFAULT_SINGLEFLIGHT_MAX_WAITERS,
            max_in_flight_keys: DEFAULT_SINGLEFLIGHT_MAX_KEYS,
            timeout: Duration::from_millis(DEFAULT_SINGLEFLIGHT_TIMEOUT_MS),
        }
    }
}

/// Result returned from [`SingleflightCoalescer::execute`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoalescedOutcome<V> {
    pub value: V,
    /// `false` for the leader that ran the DB query; `true` for coalesced followers.
    pub coalesced: bool,
}

/// Point-in-time singleflight effectiveness metrics for `/admin/v1/stats`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SingleflightStats {
    pub in_flight_keys: usize,
    pub total_requests: u64,
    pub leader_executions: u64,
    pub coalesced_requests: u64,
}

/// Convenience alias for hot-room snapshot/delta coalescing.
pub type RoomSnapshotCoalescer<V> = SingleflightCoalescer<RoomReadKey, V>;

#[derive(Debug, Clone)]
struct SharedFailure {
    code: ErrorCode,
    message: String,
    retry_after_secs: Option<u64>,
}

impl SharedFailure {
    fn from_app_error(err: &AppError) -> Self {
        Self {
            code: err.error_code(),
            message: err.client_message(),
            retry_after_secs: err.retry_after_secs(),
        }
    }

    fn into_app_error(self) -> AppError {
        match self.code {
            ErrorCode::InvalidInput => AppError::InvalidInput {
                message: self.message,
            },
            ErrorCode::Unauthenticated
            | ErrorCode::SessionRevoked
            | ErrorCode::SessionCompromised => AppError::Auth { code: self.code },
            ErrorCode::Forbidden => AppError::Forbidden,
            ErrorCode::NotFound => AppError::NotFound,
            ErrorCode::Conflict | ErrorCode::SyncGapExpired | ErrorCode::TimelineEpochReset => {
                AppError::Conflict {
                    message: self.message,
                }
            }
            ErrorCode::RateLimited => AppError::RateLimited {
                retry_after_secs: self.retry_after_secs.unwrap_or(1),
            },
            ErrorCode::PayloadTooLarge => AppError::PayloadTooLarge {
                message: self.message,
            },
            ErrorCode::QuotaExceeded => AppError::QuotaExceeded,
            ErrorCode::MediaExpired => AppError::MediaExpired,
            ErrorCode::UpgradeRequired => AppError::UpgradeRequired,
            ErrorCode::RoomCapacityReached => AppError::RoomCapacityReached,
            ErrorCode::ServiceUnavailable | ErrorCode::Internal => AppError::ExternalUnavailable {
                service: "singleflight_leader",
            },
        }
    }
}

struct InFlightSlot<V> {
    tx: watch::Sender<Option<Result<V, SharedFailure>>>,
    waiters: AtomicUsize,
}

enum SlotLookup<V> {
    Leader(Arc<InFlightSlot<V>>),
    Follower(watch::Receiver<Option<Result<V, SharedFailure>>>),
}

/// Lock-free-across-await bounded singleflight coalescer (`US-043`).
pub struct SingleflightCoalescer<K, V> {
    config: SingleflightConfig,
    in_flight: Arc<Mutex<HashMap<K, Arc<InFlightSlot<V>>>>>,
    total_requests: AtomicU64,
    leader_executions: AtomicU64,
    coalesced_requests: AtomicU64,
}

impl<K, V> SingleflightCoalescer<K, V> {
    /// Returns the number of currently active in-flight keys (0 when idle).
    #[must_use]
    pub fn in_flight_keys(&self) -> usize {
        match self.in_flight.lock() {
            Ok(guard) => guard.len(),
            Err(poisoned) => poisoned.into_inner().len(),
        }
    }

    /// Returns cumulative singleflight counters for observability & `/admin/v1/stats`.
    #[must_use]
    pub fn stats(&self) -> SingleflightStats {
        SingleflightStats {
            in_flight_keys: self.in_flight_keys(),
            total_requests: self.total_requests.load(Ordering::Relaxed),
            leader_executions: self.leader_executions.load(Ordering::Relaxed),
            coalesced_requests: self.coalesced_requests.load(Ordering::Relaxed),
        }
    }
}

impl<K, V> fmt::Debug for SingleflightCoalescer<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SingleflightCoalescer")
            .field("config", &self.config)
            .field("stats", &self.stats())
            .finish_non_exhaustive()
    }
}

impl<K, V> Default for SingleflightCoalescer<K, V>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    fn default() -> Self {
        Self::new(SingleflightConfig::default())
    }
}

impl<K, V> SingleflightCoalescer<K, V>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    /// Constructs a coalescer with explicit waiter, key-map, and timeout bounds.
    #[must_use]
    pub fn new(config: SingleflightConfig) -> Self {
        let clamped = SingleflightConfig {
            max_waiters_per_key: config.max_waiters_per_key.clamp(16, 8_192),
            max_in_flight_keys: config.max_in_flight_keys.clamp(16, 65_536),
            timeout: config
                .timeout
                .clamp(Duration::from_millis(50), Duration::from_secs(30)),
        };
        Self {
            config: clamped,
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            total_requests: AtomicU64::new(0),
            leader_executions: AtomicU64::new(0),
            coalesced_requests: AtomicU64::new(0),
        }
    }

    /// Executes `loader` once for all concurrent callers sharing `key` and immediately releases the
    /// in-flight entry once the leader finishes or times out.
    pub async fn execute<F, Fut>(&self, key: K, loader: F) -> Result<CoalescedOutcome<V>, AppError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, AppError>>,
    {
        self.total_requests.fetch_add(1, Ordering::Relaxed);
        match self.acquire_slot(&key)? {
            SlotLookup::Leader(slot) => self.run_leader(key, slot, loader).await,
            SlotLookup::Follower(rx) => self.await_follower(rx).await,
        }
    }

    fn acquire_slot(&self, key: &K) -> Result<SlotLookup<V>, AppError> {
        let mut guard = match self.in_flight.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };

        if let Some(existing) = guard.get(key) {
            let prev = existing.waiters.fetch_add(1, Ordering::AcqRel);
            if prev >= self.config.max_waiters_per_key {
                existing.waiters.fetch_sub(1, Ordering::AcqRel);
                return Err(AppError::ExternalUnavailable {
                    service: "singleflight_waiter_cap",
                });
            }
            self.coalesced_requests.fetch_add(1, Ordering::Relaxed);
            counter!(METRIC_SINGLEFLIGHT_COALESCED_TOTAL).increment(1);
            return Ok(SlotLookup::Follower(existing.tx.subscribe()));
        }

        if guard.len() >= self.config.max_in_flight_keys {
            return Err(AppError::ExternalUnavailable {
                service: "singleflight_key_cap",
            });
        }

        let (tx, _rx) = watch::channel(None);
        let slot = Arc::new(InFlightSlot {
            tx,
            waiters: AtomicUsize::new(1),
        });
        guard.insert(key.clone(), Arc::clone(&slot));
        self.leader_executions.fetch_add(1, Ordering::Relaxed);
        Ok(SlotLookup::Leader(slot))
    }

    async fn run_leader<F, Fut>(
        &self,
        key: K,
        slot: Arc<InFlightSlot<V>>,
        loader: F,
    ) -> Result<CoalescedOutcome<V>, AppError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, AppError>>,
    {
        let mut cleanup = LeaderCleanupGuard {
            in_flight: Arc::clone(&self.in_flight),
            key: Some(key),
            slot: Arc::clone(&slot),
        };

        let result = match tokio::time::timeout(self.config.timeout, loader()).await {
            Ok(res) => res,
            Err(_) => Err(AppError::ExternalUnavailable {
                service: "singleflight_timeout",
            }),
        };

        // Release entry BEFORE waking followers so any subsequent request executes fresh.
        cleanup.remove_entry();
        match result {
            Ok(val) => {
                let _ = slot.tx.send(Some(Ok(val.clone())));
                Ok(CoalescedOutcome {
                    value: val,
                    coalesced: false,
                })
            }
            Err(err) => {
                let _ = slot.tx.send(Some(Err(SharedFailure::from_app_error(&err))));
                Err(err)
            }
        }
    }

    async fn await_follower(
        &self,
        mut rx: watch::Receiver<Option<Result<V, SharedFailure>>>,
    ) -> Result<CoalescedOutcome<V>, AppError> {
        let wait_fut = async move {
            loop {
                if let Some(outcome) = rx.borrow().clone() {
                    return match outcome {
                        Ok(val) => Ok(CoalescedOutcome {
                            value: val,
                            coalesced: true,
                        }),
                        Err(fail) => Err(fail.into_app_error()),
                    };
                }
                if rx.changed().await.is_err() {
                    return Err(AppError::ExternalUnavailable {
                        service: "singleflight_leader_cancelled",
                    });
                }
            }
        };

        tokio::time::timeout(self.config.timeout, wait_fut)
            .await
            .map_err(|_| AppError::ExternalUnavailable {
                service: "singleflight_timeout",
            })?
    }
}

struct LeaderCleanupGuard<K: Eq + Hash, V> {
    in_flight: Arc<Mutex<HashMap<K, Arc<InFlightSlot<V>>>>>,
    key: Option<K>,
    slot: Arc<InFlightSlot<V>>,
}

impl<K: Eq + Hash, V> LeaderCleanupGuard<K, V> {
    fn remove_entry(&mut self) {
        if let Some(key) = self.key.take() {
            let mut guard = match self.in_flight.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if guard
                .get(&key)
                .is_some_and(|current| Arc::ptr_eq(current, &self.slot))
            {
                guard.remove(&key);
            }
        }
    }
}

impl<K: Eq + Hash, V> Drop for LeaderCleanupGuard<K, V> {
    fn drop(&mut self) {
        self.remove_entry();
    }
}

#[cfg(test)]
mod tests;

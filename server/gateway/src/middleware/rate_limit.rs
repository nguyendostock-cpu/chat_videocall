//! Bounded-memory `governor` GCRA rate-limiting middleware & background reaper (`WP-02`, `US-035`).

use std::fmt;
use std::net::IpAddr;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use governor::clock::{Clock as GovernorClock, DefaultClock};
use governor::middleware::NoOpMiddleware;
use governor::state::keyed::{DefaultHasher, HashMapStateStore};
use governor::{Quota, RateLimiter};
use metrics::counter;
use tokio::sync::watch;
use tracing::{debug, warn};
use uuid::Uuid;

use chat_common::error::AppError;

/// Default maximum distinct tracked keys per rate-limit bucket (caps RAM under spoofed IP floods).
pub const DEFAULT_MAX_TRACKED_KEYS: usize = 50_000;
/// Background cleanup interval for expired GCRA state keys (`tech-stack-decision.md` §3.1).
pub const DEFAULT_CLEANUP_INTERVAL: Duration = Duration::from_secs(60);

/// Key identifying a rate-limited actor (client IP or authenticated user).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RateLimitKey {
    Ip(IpAddr),
    User(Uuid),
}

/// Endpoint rate-limit buckets aligned with `api-design.md` §3.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RateLimitBucket {
    /// `GET /api/v1/auth/config` (`<= 30/min/IP`).
    AuthConfigIp,
    /// `POST /api/v1/auth/{register,login,password/forgot,password/reset}` (`<= 5/min/IP`).
    AuthStrictIp,
    /// `POST /api/v1/auth/refresh` (`<= 20/min/IP`).
    AuthRefreshIp,
    /// `POST /api/v1/auth/password/change` (`<= 5/min/user`).
    PasswordChangeUser,
    /// `GET /api/v1/users/search` (`<= 30/min/user`).
    UserSearchUser,
    /// General authenticated REST endpoints (`<= 120/min/user`).
    GeneralUser,
    /// Binary WebSocket `SendMessageRequest` (`<= 30 msg / 10s / user`, burst `15`, `US-035`).
    WsSendMessageUser,
    /// General unauthenticated IP fallback (`<= 60/min/IP`).
    GeneralIp,
}

impl RateLimitBucket {
    /// Low-cardinality bucket name safe for metrics and logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuthConfigIp => "auth_config_ip",
            Self::AuthStrictIp => "auth_strict_ip",
            Self::AuthRefreshIp => "auth_refresh_ip",
            Self::PasswordChangeUser => "password_change_user",
            Self::UserSearchUser => "user_search_user",
            Self::GeneralUser => "general_user",
            Self::WsSendMessageUser => "ws_send_message_user",
            Self::GeneralIp => "general_ip",
        }
    }
}

type KeyedLimiter<C> = RateLimiter<
    RateLimitKey,
    HashMapStateStore<RateLimitKey, DefaultHasher>,
    C,
    NoOpMiddleware<<C as GovernorClock>::Instant>,
>;

struct BoundedBucket<C: GovernorClock> {
    limiter: KeyedLimiter<C>,
    max_keys: usize,
}

impl<C: GovernorClock> BoundedBucket<C> {
    fn new(quota: Quota, clock: C, max_keys: usize) -> Self {
        Self {
            limiter: RateLimiter::hashmap_with_clock(quota, clock),
            max_keys: max_keys.max(1),
        }
    }

    fn check(&self, key: RateLimitKey, bucket: RateLimitBucket) -> Result<(), AppError> {
        if self.limiter.len() >= self.max_keys {
            self.limiter.retain_recent();
            self.limiter.shrink_to_fit();
            if self.limiter.len() >= self.max_keys {
                warn!(
                    service = "gateway",
                    bucket = bucket.as_str(),
                    tracked_keys = self.limiter.len(),
                    "rate limiter key table saturated after prune; shedding new key"
                );
                counter!("rate_limit_table_saturated_total", "bucket" => bucket.as_str())
                    .increment(1);
                return Err(AppError::RateLimited {
                    retry_after_secs: 5,
                });
            }
        }

        match self.limiter.check_key(&key) {
            Ok(()) => Ok(()),
            Err(not_until) => {
                let now = self.limiter.clock().now();
                let wait = not_until.wait_time_from(now);
                let retry_after_secs = wait.as_secs().max(1);
                counter!("rate_limit_rejected_total", "bucket" => bucket.as_str()).increment(1);
                Err(AppError::RateLimited { retry_after_secs })
            }
        }
    }

    fn cleanup(&self) -> usize {
        let before = self.limiter.len();
        self.limiter.retain_recent();
        self.limiter.shrink_to_fit();
        let after = self.limiter.len();
        before.saturating_sub(after)
    }

    fn len(&self) -> usize {
        self.limiter.len()
    }
}

/// Shared GCRA rate-limiter state across gateway HTTP routes (`api-design.md` §3.1 & §3.2).
pub struct RateLimitState<C: GovernorClock = DefaultClock> {
    clock: C,
    auth_config_ip: BoundedBucket<C>,
    auth_strict_ip: BoundedBucket<C>,
    auth_refresh_ip: BoundedBucket<C>,
    password_change_user: BoundedBucket<C>,
    user_search_user: BoundedBucket<C>,
    general_user: BoundedBucket<C>,
    ws_send_message_user: BoundedBucket<C>,
    general_ip: BoundedBucket<C>,
}

impl<C: GovernorClock> fmt::Debug for RateLimitState<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RateLimitState")
            .field("auth_strict_ip_keys", &self.auth_strict_ip.len())
            .field("auth_refresh_ip_keys", &self.auth_refresh_ip.len())
            .field("general_user_keys", &self.general_user.len())
            .field(
                "ws_send_message_user_keys",
                &self.ws_send_message_user.len(),
            )
            .finish_non_exhaustive()
    }
}

impl Default for RateLimitState<DefaultClock> {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLimitState<DefaultClock> {
    /// Creates production GCRA rate limiters backed by `governor::clock::DefaultClock`.
    #[must_use]
    pub fn new() -> Self {
        Self::with_clock(DefaultClock::default(), DEFAULT_MAX_TRACKED_KEYS)
    }
}

impl<C: GovernorClock + Clone> RateLimitState<C> {
    /// Creates rate limiters using an injectable `governor::clock::Clock` (e.g. `FakeRelativeClock`
    /// in unit tests) and hard key-count ceiling per bucket.
    #[must_use]
    pub fn with_clock(clock: C, max_keys_per_bucket: usize) -> Self {
        Self {
            auth_config_ip: BoundedBucket::new(
                per_minute_quota(30),
                clock.clone(),
                max_keys_per_bucket,
            ),
            auth_strict_ip: BoundedBucket::new(
                per_minute_quota(5),
                clock.clone(),
                max_keys_per_bucket,
            ),
            auth_refresh_ip: BoundedBucket::new(
                per_minute_quota(20),
                clock.clone(),
                max_keys_per_bucket,
            ),
            password_change_user: BoundedBucket::new(
                per_minute_quota(5),
                clock.clone(),
                max_keys_per_bucket,
            ),
            user_search_user: BoundedBucket::new(
                per_minute_quota(30),
                clock.clone(),
                max_keys_per_bucket,
            ),
            general_user: BoundedBucket::new(
                per_minute_quota(120),
                clock.clone(),
                max_keys_per_bucket,
            ),
            ws_send_message_user: BoundedBucket::new(
                ws_send_message_quota(),
                clock.clone(),
                max_keys_per_bucket,
            ),
            general_ip: BoundedBucket::new(
                per_minute_quota(60),
                clock.clone(),
                max_keys_per_bucket,
            ),
            clock,
        }
    }

    /// Checks and consumes 1 token for `ip` against `bucket`.
    pub fn check_ip(&self, bucket: RateLimitBucket, ip: IpAddr) -> Result<(), AppError> {
        self.bucket(bucket).check(RateLimitKey::Ip(ip), bucket)
    }

    /// Checks and consumes 1 token for `user_id` against `bucket`.
    pub fn check_user(&self, bucket: RateLimitBucket, user_id: Uuid) -> Result<(), AppError> {
        self.bucket(bucket)
            .check(RateLimitKey::User(user_id), bucket)
    }

    /// Evicts expired GCRA entries and shrinks backing hash maps across all buckets.
    pub fn cleanup_idle_keys(&self) -> usize {
        let mut evicted = 0_usize;
        evicted = evicted.saturating_add(self.auth_config_ip.cleanup());
        evicted = evicted.saturating_add(self.auth_strict_ip.cleanup());
        evicted = evicted.saturating_add(self.auth_refresh_ip.cleanup());
        evicted = evicted.saturating_add(self.password_change_user.cleanup());
        evicted = evicted.saturating_add(self.user_search_user.cleanup());
        evicted = evicted.saturating_add(self.general_user.cleanup());
        evicted = evicted.saturating_add(self.ws_send_message_user.cleanup());
        evicted = evicted.saturating_add(self.general_ip.cleanup());
        evicted
    }

    /// Returns total number of tracked keys across all buckets (for diagnostics/metrics).
    #[must_use]
    pub fn total_tracked_keys(&self) -> usize {
        self.auth_config_ip.len()
            + self.auth_strict_ip.len()
            + self.auth_refresh_ip.len()
            + self.password_change_user.len()
            + self.user_search_user.len()
            + self.general_user.len()
            + self.ws_send_message_user.len()
            + self.general_ip.len()
    }

    /// Reference to the underlying governor clock.
    #[must_use]
    pub const fn clock(&self) -> &C {
        &self.clock
    }

    const fn bucket(&self, bucket: RateLimitBucket) -> &BoundedBucket<C> {
        match bucket {
            RateLimitBucket::AuthConfigIp => &self.auth_config_ip,
            RateLimitBucket::AuthStrictIp => &self.auth_strict_ip,
            RateLimitBucket::AuthRefreshIp => &self.auth_refresh_ip,
            RateLimitBucket::PasswordChangeUser => &self.password_change_user,
            RateLimitBucket::UserSearchUser => &self.user_search_user,
            RateLimitBucket::GeneralUser => &self.general_user,
            RateLimitBucket::WsSendMessageUser => &self.ws_send_message_user,
            RateLimitBucket::GeneralIp => &self.general_ip,
        }
    }
}

/// Spawns the periodic 60s GCRA memory cleanup task that stops cleanly on drain signal.
#[must_use]
pub fn spawn_rate_limit_cleanup(
    state: Arc<RateLimitState<DefaultClock>>,
    mut drain_rx: watch::Receiver<bool>,
    interval: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Consume immediate first tick
        ticker.tick().await;
        loop {
            tokio::select! {
                biased;
                changed = drain_rx.changed() => {
                    if changed.is_err() || *drain_rx.borrow() {
                        break;
                    }
                }
                _ = ticker.tick() => {
                    let evicted = state.cleanup_idle_keys();
                    if evicted > 0 {
                        debug!(
                            service = "gateway",
                            evicted_keys = evicted,
                            remaining_keys = state.total_tracked_keys(),
                            "pruned idle GCRA rate-limit keys"
                        );
                    }
                }
            }
        }
    })
}

const WS_SEND_MSG_PERIOD: Duration = Duration::from_nanos(333_333_333);
const WS_SEND_MSG_BURST: NonZeroU32 = match NonZeroU32::new(15) {
    Some(n) => n,
    None => NonZeroU32::MIN,
};

fn per_minute_quota(per_min: u32) -> Quota {
    let nz = NonZeroU32::new(per_min.max(1)).unwrap_or(NonZeroU32::MIN);
    Quota::per_minute(nz)
}

fn ws_send_message_quota() -> Quota {
    let base = Quota::with_period(WS_SEND_MSG_PERIOD)
        .unwrap_or_else(|| Quota::per_second(WS_SEND_MSG_BURST));
    base.allow_burst(WS_SEND_MSG_BURST)
}

#[cfg(test)]
#[path = "rate_limit_tests.rs"]
mod tests;

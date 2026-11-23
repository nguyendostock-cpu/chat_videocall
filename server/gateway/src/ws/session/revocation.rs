//! WebSocket session identity and `moka`-backed `revoked_sessions` guard (`ADR-004`).

use std::fmt;
use std::time::Duration;

use moka::sync::Cache;
use uuid::Uuid;

use chat_proto::v1 as proto;

/// Authenticated WebSocket session identity handed to [`super::WsCommandDispatcher`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedSession {
    pub conn_id: Uuid,
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub session_ver: u32,
    pub supports_zstd: bool,
    pub protocol_version: u32,
    pub platform: proto::Platform,
    pub app_version: String,
}

/// Hook checked during `ClientHello` and active sessions to enforce zero blind-window revocation
/// (`ADR-004`, `US-002`, `US-003`).
///
/// `WP-09` wires `WP-02`'s shared `moka` `revoked_sessions` cache into this trait.
pub trait SessionRevocationChecker: Send + Sync + fmt::Debug {
    /// Returns `true` if `(device_id, session_ver)` has been revoked and must be rejected.
    fn is_session_revoked(&self, device_id: Uuid, session_ver: u32) -> bool;
}

/// Default no-op revocation checker (allows all sessions; useful for isolated unit tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct AllowAllRevocationChecker;

impl SessionRevocationChecker for AllowAllRevocationChecker {
    fn is_session_revoked(&self, _device_id: Uuid, _session_ver: u32) -> bool {
        false
    }
}

/// Ready-to-use `moka`-backed `revoked_sessions` cache (TTL 15m, max 50,000 entries per `ADR-004`).
#[derive(Clone)]
pub struct MokaSessionRevocationCache {
    cache: Cache<(Uuid, u32), ()>,
}

impl fmt::Debug for MokaSessionRevocationCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MokaSessionRevocationCache")
            .field("entry_count", &self.cache.entry_count())
            .finish()
    }
}

impl Default for MokaSessionRevocationCache {
    fn default() -> Self {
        Self::new(50_000, Duration::from_secs(900))
    }
}

impl MokaSessionRevocationCache {
    /// Creates a bounded TTL revocation cache (`max_capacity = 50_000`, `ttl = 15m` by default).
    #[must_use]
    pub fn new(max_capacity: u64, ttl: Duration) -> Self {
        let cache = Cache::builder()
            .max_capacity(max_capacity)
            .time_to_live(ttl)
            .build();
        Self { cache }
    }

    /// Marks `(device_id, session_ver)` as revoked immediately.
    pub fn mark_revoked(&self, device_id: Uuid, session_ver: u32) {
        self.cache.insert((device_id, session_ver), ());
    }
}

impl SessionRevocationChecker for MokaSessionRevocationCache {
    fn is_session_revoked(&self, device_id: Uuid, session_ver: u32) -> bool {
        self.cache.contains_key(&(device_id, session_ver))
    }
}

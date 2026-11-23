//! ICE/TURN credential cache with proactive `<= 80%` TTL refresh, Wi-Fi <-> Cellular ICE restart,
//! `> 20_000 ms` `NETWORK_LOST` watchdog, `10_000 ms` `CallKit` accept cleanup, and `> 45_000 ms`
//! stale incoming call push filter (`US-020`, `US-021`, `US-022`, `US-037`).

use std::fmt;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

/// Proactive ICE/TURN credential refresh watermark (`80%` of TTL elapsed, `US-037`).
pub const ICE_CACHE_REFRESH_PERCENT: u64 = 80;
/// Continuous media/ICE disconnect threshold before closing with `NETWORK_LOST` (`> 20_000 ms`, `US-020`).
pub const MEDIA_DISCONNECT_TIMEOUT_MS: i64 = 20_000;
/// Maximum time allowed after iOS `CallKit` Accept before cleaning up if media fails (`10_000 ms`, `US-021`).
pub const CALLKIT_ACCEPT_CLEANUP_TIMEOUT_MS: i64 = 10_000;
/// Maximum age of an incoming call push before discarding as stale (`> 45_000 ms`, `US-022` AC#3).
pub const STALE_INCOMING_CALL_MAX_AGE_MS: i64 = 45_000;

/// Active network interface route used to detect Wi-Fi <-> Cellular handovers (`US-020`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkRouteKind {
    Wifi,
    Cellular,
    Ethernet,
    Unknown,
}

/// Zero-PII cached STUN/TURN server entry from `GET /api/v1/calls/ice-servers`.
#[derive(Clone, PartialEq, Eq)]
pub struct IceServerEntry {
    pub urls: Vec<String>,
    pub username: Option<String>,
    pub credential: Option<String>,
}

impl fmt::Debug for IceServerEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IceServerEntry")
            .field("urls", &self.urls)
            .field("username", &self.username.as_ref().map(|_| "[REDACTED]"))
            .field(
                "credential",
                &self.credential.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Snapshot of cached ICE/TURN servers along with deterministic expiry & refresh timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedIceConfig {
    pub servers: Vec<IceServerEntry>,
    pub ttl_secs: u64,
    pub fetched_at_ms: i64,
    pub refresh_at_ms: i64,
    pub expires_at_ms: i64,
}

/// Pure in-memory ICE/TURN credentials cache (`US-037`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IceServerCache {
    cached: Option<CachedIceConfig>,
}

impl IceServerCache {
    /// Creates an empty ICE server cache.
    #[must_use]
    pub const fn new() -> Self {
        Self { cached: None }
    }

    /// Stores freshly fetched ICE servers and computes the `80%` TTL refresh deadline.
    pub fn store(&mut self, servers: Vec<IceServerEntry>, ttl_secs: u64, now_ms: i64) {
        let ttl_ms = i64::try_from(ttl_secs.saturating_mul(1_000)).unwrap_or(i64::MAX);
        let refresh_offset_ms = i64::try_from(
            ttl_secs
                .saturating_mul(1_000)
                .saturating_mul(ICE_CACHE_REFRESH_PERCENT)
                / 100,
        )
        .unwrap_or(i64::MAX);
        self.cached = Some(CachedIceConfig {
            servers,
            ttl_secs,
            fetched_at_ms: now_ms,
            refresh_at_ms: now_ms.saturating_add(refresh_offset_ms),
            expires_at_ms: now_ms.saturating_add(ttl_ms),
        });
    }

    /// Returns cached ICE servers if present and strictly unexpired at `now_ms`.
    #[must_use]
    pub fn get_valid(&self, now_ms: i64) -> Option<&[IceServerEntry]> {
        let entry = self.cached.as_ref()?;
        if entry.servers.is_empty() || now_ms >= entry.expires_at_ms {
            return None;
        }
        Some(&entry.servers)
    }

    /// Returns `true` when the cache is empty, expired, or has reached the `80%` TTL watermark
    /// so credentials should be refreshed before expiring (`US-037`).
    #[must_use]
    pub fn needs_refresh(&self, now_ms: i64) -> bool {
        let Some(entry) = self.cached.as_ref() else {
            return true;
        };
        entry.servers.is_empty() || now_ms >= entry.refresh_at_ms
    }

    /// Returns `true` when no valid unexpired credentials remain.
    #[must_use]
    pub fn is_expired(&self, now_ms: i64) -> bool {
        self.get_valid(now_ms).is_none()
    }

    /// Returns metadata of the current cache snapshot, if any.
    #[must_use]
    pub const fn snapshot(&self) -> Option<&CachedIceConfig> {
        self.cached.as_ref()
    }

    /// Clears cached credentials (e.g., on logout or account switch).
    pub fn clear(&mut self) {
        self.cached = None;
    }
}

/// Pure ICE restart / disconnect / `CallKit` cleanup timer tracker (`US-020`, `US-021`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IceRecoveryTracker {
    current_route: Option<NetworkRouteKind>,
    disconnected_since_ms: Option<i64>,
    callkit_accepted_at_ms: Option<i64>,
}

impl IceRecoveryTracker {
    /// Creates a clean ICE recovery tracker.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            current_route: None,
            disconnected_since_ms: None,
            callkit_accepted_at_ms: None,
        }
    }

    /// Records the initial or switched network route; returns `true` when a handover
    /// (e.g. Wi-Fi <-> 4G/5G) occurred and an ICE restart must be triggered.
    pub fn on_network_route_changed(&mut self, new_route: NetworkRouteKind, now_ms: i64) -> bool {
        let switched = self
            .current_route
            .is_some_and(|prev| prev != new_route && new_route != NetworkRouteKind::Unknown);
        self.current_route = Some(new_route);
        if switched {
            let _ = self.disconnected_since_ms.get_or_insert(now_ms);
        }
        switched
    }

    /// Marks media/ICE transport as disconnected (preserves original timestamp on repeated calls).
    pub fn on_media_disconnected(&mut self, now_ms: i64) {
        let _ = self.disconnected_since_ms.get_or_insert(now_ms);
    }

    /// Marks media/ICE transport as connected and clears both disconnect & `CallKit` timers.
    pub const fn on_media_connected(&mut self) {
        self.disconnected_since_ms = None;
        self.callkit_accepted_at_ms = None;
    }

    /// Starts the `10_000 ms` `CallKit` cleanup timer upon local Accept (`US-021`).
    pub const fn on_callkit_accepted(&mut self, now_ms: i64) {
        self.callkit_accepted_at_ms = Some(now_ms);
    }

    /// Returns `true` when media/ICE has remained continuously disconnected for `> 20_000 ms`.
    #[must_use]
    pub fn is_network_lost(&self, now_ms: i64) -> bool {
        self.disconnected_since_ms
            .is_some_and(|since| now_ms.saturating_sub(since) > MEDIA_DISCONNECT_TIMEOUT_MS)
    }

    /// Returns `true` when `>= 10_000 ms` elapsed after `CallKit` Accept without media connecting.
    #[must_use]
    pub fn is_callkit_accept_timed_out(&self, now_ms: i64) -> bool {
        self.callkit_accepted_at_ms
            .is_some_and(|since| now_ms.saturating_sub(since) >= CALLKIT_ACCEPT_CLEANUP_TIMEOUT_MS)
    }

    /// Resets all recovery timers for a fresh call.
    pub const fn reset(&mut self) {
        self.disconnected_since_ms = None;
        self.callkit_accepted_at_ms = None;
    }
}

/// Returns `true` when an incoming call push is older than `45_000 ms` and must be dropped
/// without ringing (`US-022` AC#3).
#[must_use]
pub const fn is_stale_incoming_call(created_at_ms: i64, now_ms: i64) -> bool {
    now_ms.saturating_sub(created_at_ms) > STALE_INCOMING_CALL_MAX_AGE_MS
}

/// Builds a `CallIceRestart` Protobuf wire payload for Wi-Fi <-> 4G/5G handover (`US-020`).
#[must_use]
pub fn build_ice_restart_frame(
    call_id: &str,
    sdp_offer: String,
    is_answer: bool,
) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::CallIceRestart(proto::CallIceRestart {
            call_id: call_id.to_owned(),
            sdp_offer,
            is_answer,
        })),
    }
}

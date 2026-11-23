//! Pure Functional Core for TURN ICE server generation and SSRF peer IP checks (`US-018`, `US-037`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use uuid::Uuid;

use chat_common::config::{DEFAULT_TURN_DOMAIN, TurnServerConfig};
use chat_common::error::AppError;

use super::turn_hmac::turn_hmac_sha1_base64;
use super::types::{IceServerEntry, IceServersResponse};

/// Minimum TURN credential TTL returned to WebRTC clients (12 hours).
const MIN_CLIENT_TURN_TTL_SECS: u64 = 43_200;
/// Maximum TURN credential TTL returned to WebRTC clients (24 hours).
const MAX_CLIENT_TURN_TTL_SECS: u64 = 86_400;

/// Builds ephemeral STUN/TURN/TURN-TLS credentials signed with RFC 2104 HMAC-SHA1.
pub fn build_ice_servers_response(
    cfg: &TurnServerConfig,
    user_id: Uuid,
    now_unix_secs: i64,
) -> Result<IceServersResponse, AppError> {
    let secret = cfg
        .shared_secret
        .as_ref()
        .map(|s| s.expose().trim())
        .filter(|s| !s.is_empty())
        .ok_or(AppError::ExternalUnavailable {
            service: "turn_credentials",
        })?;

    let ttl_secs = cfg
        .ttl_secs
        .clamp(MIN_CLIENT_TURN_TTL_SECS, MAX_CLIENT_TURN_TTL_SECS);
    let ttl_i64 = i64::try_from(ttl_secs).unwrap_or(43_200);
    let expires_at = now_unix_secs.saturating_add(ttl_i64);
    let username = format!("{expires_at}:{user_id}");
    let credential = turn_hmac_sha1_base64(secret, &username);

    let host = normalize_turn_host(&cfg.domain);

    let ice_servers = vec![
        IceServerEntry {
            urls: vec![format!("stun:{host}:3478")],
            username: None,
            credential: None,
        },
        IceServerEntry {
            urls: vec![
                format!("turn:{host}:3478?transport=udp"),
                format!("turn:{host}:3478?transport=tcp"),
                format!("turns:{host}:443?transport=tcp"),
            ],
            username: Some(username),
            credential: Some(credential),
        },
    ];

    Ok(IceServersResponse {
        ttl_secs,
        ice_servers,
    })
}

/// Returns `true` if `ip` belongs to a forbidden internal, loopback, link-local,
/// CGNAT, unique-local, unspecified, broadcast, or multicast SSRF target range.
#[must_use]
pub const fn is_forbidden_turn_peer_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_v4(v4),
        IpAddr::V6(v6) => is_forbidden_v6(v6),
    }
}

const fn is_forbidden_v4(ip: Ipv4Addr) -> bool {
    let [o0, o1, _, _] = ip.octets();
    let is_this_network = o0 == 0; // 0.0.0.0/8
    let is_rfc1918_10 = o0 == 10; // 10.0.0.0/8
    let is_cgnat = o0 == 100 && (o1 & 0b1100_0000) == 64; // 100.64.0.0/10
    let is_rfc1918_172 = o0 == 172 && o1 >= 16 && o1 <= 31; // 172.16.0.0/12
    let is_rfc1918_192 = o0 == 192 && o1 == 168; // 192.168.0.0/16

    is_this_network
        || is_rfc1918_10
        || is_cgnat
        || ip.is_loopback()
        || ip.is_link_local()
        || is_rfc1918_172
        || is_rfc1918_192
        || ip.is_multicast()
        || ip.is_broadcast()
}

const fn is_forbidden_v6(ip: Ipv6Addr) -> bool {
    if let Some(mapped_v4) = ip.to_ipv4_mapped() {
        return is_forbidden_v4(mapped_v4);
    }
    let [s0, ..] = ip.segments();
    let is_ula = (s0 & 0xfe00) == 0xfc00; // fc00::/7
    let is_link_local = (s0 & 0xffc0) == 0xfe80; // fe80::/10

    ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || is_ula || is_link_local
}

fn normalize_turn_host(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        DEFAULT_TURN_DOMAIN
    } else {
        trimmed
    }
}

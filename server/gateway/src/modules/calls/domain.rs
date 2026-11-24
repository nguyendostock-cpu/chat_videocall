//! Pure Functional Core for TURN ICE server generation, IP-binding, Geo-Region mapping & SSRF checks.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use uuid::Uuid;

use chat_common::config::{DEFAULT_TURN_DOMAIN, RegionMediaConfig, TurnServerConfig};
use chat_common::error::AppError;
use chat_common::turn_binding::{TurnIpBindingScope, issue_ephemeral_turn_credential};
use chat_sfu_node::region::{RegionEndpoint, RegionHealthStatus, RegionSelection};

use super::types::{
    IceServerEntry, IceServersResponse, MediaRegionEndpointDto, MediaRegionsResponse,
};

/// Minimum TURN credential TTL returned to WebRTC clients (12 hours).
const MIN_CLIENT_TURN_TTL_SECS: u64 = 43_200;
/// Maximum TURN credential TTL returned to WebRTC clients (24 hours).
const MAX_CLIENT_TURN_TTL_SECS: u64 = 86_400;

/// Builds ephemeral STUN/TURN/TURN-TLS credentials without IP-binding (legacy Phase 2 helper).
pub fn build_ice_servers_response(
    cfg: &TurnServerConfig,
    user_id: Uuid,
    now_unix_secs: i64,
) -> Result<IceServersResponse, AppError> {
    let disabled_ip_binding = RegionMediaConfig {
        turn_ip_binding_enabled: false,
        ..RegionMediaConfig::default()
    };
    build_ice_servers_with_options(
        cfg,
        user_id,
        now_unix_secs,
        None,
        &disabled_ip_binding,
        None,
    )
}

/// Builds ephemeral STUN/TURN credentials with optional `SEC-G2-L01` IP-binding and Geo-Region failover.
pub fn build_ice_servers_with_options(
    cfg: &TurnServerConfig,
    user_id: Uuid,
    now_unix_secs: i64,
    client_ip: Option<IpAddr>,
    region_cfg: &RegionMediaConfig,
    selection: Option<&RegionSelection>,
) -> Result<IceServersResponse, AppError> {
    let secret = cfg
        .shared_secret
        .as_ref()
        .filter(|s| !s.expose().trim().is_empty())
        .ok_or(AppError::ExternalUnavailable {
            service: "turn_credentials",
        })?;

    let ttl_secs = cfg
        .ttl_secs
        .clamp(MIN_CLIENT_TURN_TTL_SECS, MAX_CLIENT_TURN_TTL_SECS);
    let bound_ip = if region_cfg.turn_ip_binding_enabled {
        client_ip
    } else {
        None
    };
    let issued = issue_ephemeral_turn_credential(
        secret,
        user_id,
        now_unix_secs,
        ttl_secs,
        bound_ip,
        region_cfg.turn_ip_binding_salt.as_ref(),
        TurnIpBindingScope::ExactIp,
    )?;

    let host = normalize_turn_host(&cfg.domain);
    let (stun_urls, turn_urls) = resolve_ice_urls(host, selection);

    let ice_servers = vec![
        IceServerEntry {
            urls: stun_urls,
            username: None,
            credential: None,
        },
        IceServerEntry {
            urls: turn_urls,
            username: Some(issued.username),
            credential: Some(issued.credential.expose().clone()),
        },
    ];

    Ok(IceServersResponse {
        ttl_secs,
        ice_servers,
        selected_region: selection.map(|sel| sel.selected.region_code.clone()),
        failover_applied: selection.is_some_and(|sel| sel.failover_applied),
        fallback_regions: selection.map_or_else(Vec::new, |sel| {
            sel.fallback_regions
                .iter()
                .map(|r| r.region_code.clone())
                .collect()
        }),
        turn_client_ip_bound: issued.ip_binding.is_some(),
    })
}

/// Maps [`RegionEndpoint`] snapshots into `GET /api/v1/calls/regions` wire DTOs.
#[must_use]
pub fn build_media_regions_response(
    endpoints: &[RegionEndpoint],
    default_region: Option<String>,
) -> MediaRegionsResponse {
    let regions = endpoints
        .iter()
        .map(|ep| MediaRegionEndpointDto {
            region_code: ep.region_code.clone(),
            display_name: ep.display_name.clone(),
            sfu_signaling_endpoint: ep.sfu_signaling_endpoint.clone(),
            health_status: region_health_as_str(ep.health_status).to_owned(),
            cpu_core_pct: ep.cpu_core_pct,
            priority_weight: i16::try_from(ep.priority_weight).unwrap_or(i16::MAX),
        })
        .collect();
    MediaRegionsResponse {
        regions,
        default_region,
    }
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

fn resolve_ice_urls(host: &str, selection: Option<&RegionSelection>) -> (Vec<String>, Vec<String>) {
    if let Some(sel) = selection
        && !sel.selected.turn_urls.is_empty()
    {
        let mut stun = Vec::new();
        let mut turn = Vec::new();
        for url in &sel.selected.turn_urls {
            if url.starts_with("stun:") || url.starts_with("stuns:") {
                stun.push(url.clone());
            } else {
                turn.push(url.clone());
            }
        }
        if stun.is_empty() {
            stun.push(format!("stun:{host}:3478"));
        }
        if !turn.is_empty() {
            return (stun, turn);
        }
    }
    (
        vec![format!("stun:{host}:3478")],
        vec![
            format!("turn:{host}:3478?transport=udp"),
            format!("turn:{host}:3478?transport=tcp"),
            format!("turns:{host}:443?transport=tcp"),
        ],
    )
}

const fn region_health_as_str(status: RegionHealthStatus) -> &'static str {
    match status {
        RegionHealthStatus::Healthy => "HEALTHY",
        RegionHealthStatus::Degraded => "DEGRADED",
        RegionHealthStatus::Unhealthy => "UNHEALTHY",
        RegionHealthStatus::Draining => "DRAINING",
    }
}

const fn is_forbidden_v4(ip: Ipv4Addr) -> bool {
    let [o0, o1, _, _] = ip.octets();
    let is_this_network = o0 == 0;
    let is_rfc1918_10 = o0 == 10;
    let is_cgnat = o0 == 100 && (o1 & 0b1100_0000) == 64;
    let is_rfc1918_172 = o0 == 172 && o1 >= 16 && o1 <= 31;
    let is_rfc1918_192 = o0 == 192 && o1 == 168;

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
    let is_ula = (s0 & 0xfe00) == 0xfc00;
    let is_link_local = (s0 & 0xffc0) == 0xfe80;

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

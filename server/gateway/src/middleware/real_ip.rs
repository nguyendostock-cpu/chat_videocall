//! Real client IP extraction (`PROXY` protocol v1/v2 & CIDR trusted-peer headers, `WP-02`, `HRK-G3-P2-02`).

#[path = "real_ip_proxy.rs"]
mod proxy_protocol;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use axum::extract::{ConnectInfo, FromRef, FromRequestParts, Request, State};
use axum::http::HeaderMap;
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::Response;

use chat_common::error::AppError;

#[cfg(test)]
use proxy_protocol::PROXY_V2_SIGNATURE;
pub use proxy_protocol::{parse_proxy_protocol_v1, parse_proxy_protocol_v2};

/// Verified real client IP extracted by [`real_ip_middleware`] or [`ClientIp`] extractor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientIp(pub IpAddr);

/// IPv4 or IPv6 network CIDR entry (single IPs normalize to `/32` or `/128`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpCidr {
    V4 { network: u32, mask: u32 },
    V6 { network: u128, mask: u128 },
}

impl IpCidr {
    /// Creates a host-only CIDR entry (`/32` for IPv4, `/128` for IPv6).
    #[must_use]
    pub fn from_ip(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(v4) => Self::V4 {
                network: u32::from(v4),
                mask: u32::MAX,
            },
            IpAddr::V6(v6) => Self::V6 {
                network: u128::from(v6),
                mask: u128::MAX,
            },
        }
    }

    /// Parses a single IP (`127.0.0.1`, `::1`) or CIDR (`172.16.0.0/12`, `fc00::/7`).
    pub fn parse(raw: &str) -> Result<Self, AppError> {
        let trimmed = raw.trim();
        let Some((ip_str, prefix_str)) = trimmed.split_once('/') else {
            let ip = trimmed
                .parse::<IpAddr>()
                .map_err(|_| AppError::InvalidInput {
                    message: format!("invalid trusted proxy IP/CIDR: {trimmed}"),
                })?;
            return Ok(Self::from_ip(ip));
        };
        if prefix_str.is_empty() || !prefix_str.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AppError::InvalidInput {
                message: format!("invalid CIDR prefix in trusted proxy: {trimmed}"),
            });
        }
        let ip = ip_str
            .parse::<IpAddr>()
            .map_err(|_| AppError::InvalidInput {
                message: format!("invalid IP in trusted proxy CIDR: {trimmed}"),
            })?;
        let prefix = prefix_str
            .parse::<u8>()
            .map_err(|_| AppError::InvalidInput {
                message: format!("invalid CIDR prefix in trusted proxy: {trimmed}"),
            })?;
        match ip {
            IpAddr::V4(v4) if prefix <= 32 => {
                let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
                Ok(Self::V4 {
                    network: u32::from(v4) & mask,
                    mask,
                })
            }
            IpAddr::V6(v6) if prefix <= 128 => {
                let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
                Ok(Self::V6 {
                    network: u128::from(v6) & mask,
                    mask,
                })
            }
            _ => Err(AppError::InvalidInput {
                message: format!("CIDR prefix out of range in trusted proxy: {trimmed}"),
            }),
        }
    }

    /// Returns `true` when `ip` falls inside this CIDR network.
    #[must_use]
    pub fn contains(self, ip: IpAddr) -> bool {
        match (self, ip) {
            (Self::V4 { network, mask }, IpAddr::V4(v4)) => (u32::from(v4) & mask) == network,
            (Self::V6 { network, mask }, IpAddr::V6(v6)) => (u128::from(v6) & mask) == network,
            _ => false,
        }
    }
}

/// Allowlist of trusted reverse proxies (single IPs and IPv4/IPv6 CIDRs) allowed to forward
/// `X-Real-IP` / `X-Forwarded-For` headers or PROXY protocol headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedProxies {
    cidrs: Vec<IpCidr>,
}

impl Default for TrustedProxies {
    fn default() -> Self {
        Self::loopback_only()
    }
}

impl TrustedProxies {
    /// Trusts only loopback proxies (`127.0.0.1` and `::1`), matching single-VPS Nginx L4/L7.
    #[must_use]
    pub fn loopback_only() -> Self {
        Self::new(vec![
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
        ])
    }

    /// Creates a [`TrustedProxies`] allowlist from explicit proxy IP addresses.
    #[must_use]
    pub fn new(peers: Vec<IpAddr>) -> Self {
        Self {
            cidrs: peers.into_iter().map(IpCidr::from_ip).collect(),
        }
    }

    /// Creates a [`TrustedProxies`] allowlist from parsed [`IpCidr`] entries.
    #[must_use]
    pub const fn from_cidrs(cidrs: Vec<IpCidr>) -> Self {
        Self { cidrs }
    }

    /// Parses a comma-separated list of single IPs and/or IPv4/IPv6 CIDRs.
    /// Falls back to [`TrustedProxies::loopback_only`] when no non-empty entries exist.
    pub fn parse_csv(raw: &str) -> Result<Self, AppError> {
        let mut cidrs = Vec::new();
        for segment in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            cidrs.push(IpCidr::parse(segment)?);
        }
        if cidrs.is_empty() {
            return Ok(Self::loopback_only());
        }
        Ok(Self { cidrs })
    }

    /// Returns `true` when `peer` matches any trusted proxy IP or CIDR range.
    #[must_use]
    pub fn is_trusted(&self, peer: IpAddr) -> bool {
        self.cidrs.iter().any(|cidr| cidr.contains(peer))
    }
}

/// Resolves the real client [`IpAddr`] given the immediate TCP peer IP and request headers.
///
/// Forwarding headers (`X-Real-IP`, `X-Forwarded-For`) are ONLY honored when `peer_ip` is in
/// `trusted_proxies`, preventing trivial IP spoofing against GCRA rate limits.
#[must_use]
pub fn extract_client_ip(
    peer_ip: Option<IpAddr>,
    headers: &HeaderMap,
    trusted_proxies: &TrustedProxies,
) -> IpAddr {
    let Some(peer) = peer_ip else {
        return IpAddr::V4(Ipv4Addr::LOCALHOST);
    };

    if !trusted_proxies.is_trusted(peer) {
        return peer;
    }

    if let Some(real_ip) = headers
        .get("x-real-ip")
        .and_then(|val| val.to_str().ok())
        .and_then(|raw| raw.trim().parse::<IpAddr>().ok())
    {
        return real_ip;
    }

    if let Some(xff_raw) = headers
        .get("x-forwarded-for")
        .and_then(|val| val.to_str().ok())
    {
        let mut candidates = xff_raw
            .split(',')
            .filter_map(|segment| segment.trim().parse::<IpAddr>().ok())
            .collect::<Vec<_>>();
        // Walk from rightmost hop (closest proxy) to leftmost; return first non-trusted IP.
        for ip in candidates.iter().rev().copied() {
            if !trusted_proxies.is_trusted(ip) {
                return ip;
            }
        }
        if let Some(first) = candidates.drain(..).next() {
            return first;
        }
    }

    peer
}

/// Axum middleware that extracts the verified [`ClientIp`] and inserts it into request extensions.
pub async fn real_ip_middleware(
    State(trusted): State<TrustedProxies>,
    mut req: Request,
    next: Next,
) -> Response {
    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip());
    let resolved = extract_client_ip(peer_ip, req.headers(), &trusted);
    req.extensions_mut().insert(ClientIp(resolved));
    next.run(req).await
}

impl<S> FromRequestParts<S> for ClientIp
where
    S: Send + Sync,
    TrustedProxies: FromRef<S>,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        if let Some(cached) = parts.extensions.get::<Self>().copied() {
            return Ok(cached);
        }
        let trusted = TrustedProxies::from_ref(state);
        let peer_ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ci| ci.0.ip());
        Ok(Self(extract_client_ip(peer_ip, &parts.headers, &trusted)))
    }
}

#[cfg(test)]
#[path = "real_ip_tests.rs"]
mod tests;

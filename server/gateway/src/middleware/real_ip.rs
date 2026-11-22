//! Real client IP extraction (`PROXY` protocol v1/v2 & trusted-peer headers, `WP-02`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};

use axum::extract::{ConnectInfo, FromRef, FromRequestParts, Request, State};
use axum::http::HeaderMap;
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::Response;

use chat_common::error::AppError;

/// Maximum PROXY protocol v1 header length per `HAProxy` specification (107 bytes).
const PROXY_V1_MAX_LEN: usize = 107;
/// Binary signature for `HAProxy` PROXY protocol v2 (12 bytes).
const PROXY_V2_SIGNATURE: [u8; 12] = [
    0x0D, 0x0A, 0x0D, 0x0A, 0x00, 0x0D, 0x0A, 0x51, 0x55, 0x49, 0x54, 0x0A,
];

/// Verified real client IP extracted by [`real_ip_middleware`] or [`ClientIp`] extractor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientIp(pub IpAddr);

/// List of trusted reverse proxies (e.g. local Nginx L4/L7 `127.0.0.1` / `::1`) allowed to
/// forward `X-Real-IP` / `X-Forwarded-For` headers or PROXY protocol headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedProxies {
    peers: Vec<IpAddr>,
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
        Self {
            peers: vec![
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                IpAddr::V6(Ipv6Addr::LOCALHOST),
            ],
        }
    }

    /// Creates a [`TrustedProxies`] allowlist from explicit proxy IP addresses.
    #[must_use]
    pub const fn new(peers: Vec<IpAddr>) -> Self {
        Self { peers }
    }

    /// Returns `true` when `peer` is an explicitly trusted proxy address.
    #[must_use]
    pub fn is_trusted(&self, peer: IpAddr) -> bool {
        self.peers.contains(&peer)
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

/// Parses an `HAProxy` PROXY protocol v1 text header (`PROXY TCP4 <src> <dst> <sport> <dport>\r\n`).
///
/// Returns `(client_socket_addr, consumed_bytes)` on success.
pub fn parse_proxy_protocol_v1(buf: &[u8]) -> Result<(SocketAddr, usize), AppError> {
    let search_len = buf.len().min(PROXY_V1_MAX_LEN);
    let window = buf
        .get(..search_len)
        .ok_or_else(|| AppError::InvalidInput {
            message: "empty PROXY v1 buffer".to_owned(),
        })?;

    let crlf_pos = window
        .windows(2)
        .position(|pair| pair == b"\r\n")
        .ok_or_else(|| AppError::InvalidInput {
            message: "incomplete or oversized PROXY v1 header".to_owned(),
        })?;

    let line_bytes = window
        .get(..crlf_pos)
        .ok_or_else(|| AppError::InvalidInput {
            message: "invalid PROXY v1 slice".to_owned(),
        })?;
    let line = std::str::from_utf8(line_bytes).map_err(|_| AppError::InvalidInput {
        message: "non-UTF8 PROXY v1 header".to_owned(),
    })?;

    let mut parts = line.split(' ');
    let magic = parts.next();
    let proto = parts.next();
    let src_ip_str = parts.next();
    let _dst_ip_str = parts.next();
    let src_port_str = parts.next();
    let _dst_port_str = parts.next();

    if magic != Some("PROXY") || parts.next().is_some() {
        return Err(AppError::InvalidInput {
            message: "malformed PROXY v1 line".to_owned(),
        });
    }

    let (Some(proto_val), Some(ip_str), Some(port_str)) = (proto, src_ip_str, src_port_str) else {
        return Err(AppError::InvalidInput {
            message: "missing PROXY v1 fields".to_owned(),
        });
    };

    let src_ip: IpAddr = ip_str.parse().map_err(|_| AppError::InvalidInput {
        message: "invalid PROXY v1 source IP".to_owned(),
    })?;
    let src_port: u16 = port_str.parse().map_err(|_| AppError::InvalidInput {
        message: "invalid PROXY v1 source port".to_owned(),
    })?;

    let valid_family = matches!(
        (proto_val, src_ip),
        ("TCP4", IpAddr::V4(_)) | ("TCP6", IpAddr::V6(_))
    );
    if !valid_family {
        return Err(AppError::InvalidInput {
            message: "PROXY v1 address family mismatch".to_owned(),
        });
    }

    Ok((SocketAddr::new(src_ip, src_port), crlf_pos + 2))
}

/// Parses an `HAProxy` PROXY protocol v2 binary header.
///
/// Returns `(Some(client_addr), total_header_bytes)` for `PROXY` command over IPv4/IPv6,
/// `(None, total_header_bytes)` for `LOCAL` health-check frames, or an error on invalid input.
pub fn parse_proxy_protocol_v2(buf: &[u8]) -> Result<(Option<SocketAddr>, usize), AppError> {
    let header = buf.get(..16).ok_or_else(|| AppError::InvalidInput {
        message: "truncated PROXY v2 header".to_owned(),
    })?;

    if header.get(..12) != Some(&PROXY_V2_SIGNATURE) {
        return Err(AppError::InvalidInput {
            message: "invalid PROXY v2 signature".to_owned(),
        });
    }

    let ver_cmd = *header.get(12).ok_or_else(|| AppError::InvalidInput {
        message: "missing PROXY v2 version/command".to_owned(),
    })?;
    let version = ver_cmd >> 4;
    let command = ver_cmd & 0x0F;
    if version != 2 {
        return Err(AppError::InvalidInput {
            message: "unsupported PROXY v2 version".to_owned(),
        });
    }

    let fam_proto = *header.get(13).ok_or_else(|| AppError::InvalidInput {
        message: "missing PROXY v2 family".to_owned(),
    })?;
    let len_hi = *header.get(14).ok_or_else(|| AppError::InvalidInput {
        message: "missing PROXY v2 length".to_owned(),
    })?;
    let len_lo = *header.get(15).ok_or_else(|| AppError::InvalidInput {
        message: "missing PROXY v2 length".to_owned(),
    })?;
    let addr_len = usize::from(u16::from_be_bytes([len_hi, len_lo]));
    let total_len = 16_usize.saturating_add(addr_len);

    let payload = buf
        .get(16..total_len)
        .ok_or_else(|| AppError::InvalidInput {
            message: "truncated PROXY v2 address payload".to_owned(),
        })?;

    if command == 0 {
        // LOCAL command (e.g. proxy healthcheck)
        return Ok((None, total_len));
    }
    if command != 1 {
        return Err(AppError::InvalidInput {
            message: "invalid PROXY v2 command".to_owned(),
        });
    }

    let family = fam_proto >> 4;
    match family {
        1 => {
            // AF_INET (4 src + 4 dst + 2 sport + 2 dport = 12 bytes)
            let src_bytes: [u8; 4] = payload
                .get(0..4)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| AppError::InvalidInput {
                    message: "truncated PROXY v2 IPv4 source".to_owned(),
                })?;
            let port_bytes: [u8; 2] = payload
                .get(8..10)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| AppError::InvalidInput {
                    message: "truncated PROXY v2 IPv4 port".to_owned(),
                })?;
            let addr = SocketAddr::V4(SocketAddrV4::new(
                Ipv4Addr::from(src_bytes),
                u16::from_be_bytes(port_bytes),
            ));
            Ok((Some(addr), total_len))
        }
        2 => {
            // AF_INET6 (16 src + 16 dst + 2 sport + 2 dport = 36 bytes)
            let src_bytes: [u8; 16] = payload
                .get(0..16)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| AppError::InvalidInput {
                    message: "truncated PROXY v2 IPv6 source".to_owned(),
                })?;
            let port_bytes: [u8; 2] = payload
                .get(32..34)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| AppError::InvalidInput {
                    message: "truncated PROXY v2 IPv6 port".to_owned(),
                })?;
            let addr = SocketAddr::V6(SocketAddrV6::new(
                Ipv6Addr::from(src_bytes),
                u16::from_be_bytes(port_bytes),
                0,
                0,
            ));
            Ok((Some(addr), total_len))
        }
        _ => Ok((None, total_len)),
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

    use axum::http::{HeaderMap, HeaderValue};

    use super::{
        PROXY_V2_SIGNATURE, TrustedProxies, extract_client_ip, parse_proxy_protocol_v1,
        parse_proxy_protocol_v2,
    };

    #[test]
    fn extract_client_ip_honors_forwarded_header_only_from_trusted_proxy() {
        // Arrange
        let trusted = TrustedProxies::loopback_only();
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.77, 127.0.0.1"),
        );

        // Act
        let from_trusted =
            extract_client_ip(Some(IpAddr::V4(Ipv4Addr::LOCALHOST)), &headers, &trusted);
        let from_untrusted = extract_client_ip(
            Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9))),
            &headers,
            &trusted,
        );

        // Assert
        assert_eq!(from_trusted, IpAddr::V4(Ipv4Addr::new(198, 51, 100, 77)));
        assert_eq!(from_untrusted, IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9)));
    }

    #[test]
    fn parse_proxy_protocol_v1_extracts_ipv4_and_rejects_malformed() {
        // Arrange
        let valid = b"PROXY TCP4 198.51.100.42 127.0.0.1 54321 443\r\nGET /healthz";
        let malformed = b"PROXY TCP4 198.51.100.42\r\n";

        // Act
        let (addr, consumed) = parse_proxy_protocol_v1(valid).unwrap();
        let err = parse_proxy_protocol_v1(malformed);

        // Assert
        assert_eq!(
            addr,
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 42)), 54321)
        );
        assert_eq!(
            consumed,
            b"PROXY TCP4 198.51.100.42 127.0.0.1 54321 443\r\n".len()
        );
        assert!(err.is_err());
    }

    #[test]
    fn parse_proxy_protocol_v2_extracts_ipv6_source() {
        // Arrange
        let mut packet = Vec::new();
        packet.extend_from_slice(&PROXY_V2_SIGNATURE);
        packet.push(0x21); // v2 + PROXY
        packet.push(0x21); // AF_INET6 + STREAM
        packet.extend_from_slice(&36_u16.to_be_bytes());
        let src_ip = Ipv6Addr::new(0x2001, 0x0db8, 0, 0, 0, 0, 0, 0x42);
        packet.extend_from_slice(&src_ip.octets());
        packet.extend_from_slice(&Ipv6Addr::LOCALHOST.octets());
        packet.extend_from_slice(&51_234_u16.to_be_bytes());
        packet.extend_from_slice(&443_u16.to_be_bytes());

        // Act
        let (addr, consumed) = parse_proxy_protocol_v2(&packet).unwrap();

        // Assert
        assert_eq!(consumed, 52);
        assert_eq!(addr, Some(SocketAddr::new(IpAddr::V6(src_ip), 51_234)));
    }
}

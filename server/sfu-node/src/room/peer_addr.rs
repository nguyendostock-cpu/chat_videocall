//! Remote UDP endpoint SSRF validation for `CONNECT_TRANSPORT` (`SEC-G3-H02`, `TM-09`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::backend::SfuError;

/// Validates a client-supplied remote UDP [`SocketAddr`] against SSRF targets (`TM-09`).
///
/// Always rejects:
/// - `port == 0`
/// - Unspecified (`0.0.0.0/8`, `::`)
/// - Broadcast (`255.255.255.255`)
/// - Multicast (`224.0.0.0/4`, `ff00::/8`)
/// - Link-local (`169.254.0.0/16`, `fe80::/10`, including IPv4-mapped IPv6)
///
/// When `allow_loopback_and_private` is `false` (i.e. `!bind_ip.is_loopback()`), also rejects:
/// - Loopback (`127.0.0.0/8`, `::1`, `::ffff:127.0.0.0/104`)
/// - RFC 1918 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`)
/// - CGNAT (`100.64.0.0/10`)
/// - IPv6 ULA (`fc00::/7`)
pub fn validate_remote_udp_addr(
    addr: SocketAddr,
    allow_loopback_and_private: bool,
) -> Result<(), SfuError> {
    if addr.port() == 0 {
        return Err(SfuError::InvalidInput {
            message: "remote UDP port must be > 0".to_owned(),
        });
    }
    if is_forbidden_remote_ip(addr.ip(), allow_loopback_and_private) {
        return Err(SfuError::InvalidInput {
            message: "remote UDP address is in a forbidden SSRF range".to_owned(),
        });
    }
    Ok(())
}

/// Returns `true` if `ip` is forbidden for SFU UDP forwarding under the active bind mode.
#[must_use]
pub const fn is_forbidden_remote_ip(ip: IpAddr, allow_loopback_and_private: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_v4(v4, allow_loopback_and_private),
        IpAddr::V6(v6) => is_forbidden_v6(v6, allow_loopback_and_private),
    }
}

const fn is_forbidden_v4(ip: Ipv4Addr, allow_loopback_and_private: bool) -> bool {
    let [o0, o1, _, _] = ip.octets();
    let is_this_network = o0 == 0; // 0.0.0.0/8
    if is_this_network || ip.is_broadcast() || ip.is_multicast() || ip.is_link_local() {
        return true;
    }
    if allow_loopback_and_private {
        return false;
    }
    let is_rfc1918_10 = o0 == 10; // 10.0.0.0/8
    let is_cgnat = o0 == 100 && (o1 & 0b1100_0000) == 64; // 100.64.0.0/10
    let is_rfc1918_172 = o0 == 172 && o1 >= 16 && o1 <= 31; // 172.16.0.0/12
    let is_rfc1918_192 = o0 == 192 && o1 == 168; // 192.168.0.0/16
    ip.is_loopback() || is_rfc1918_10 || is_cgnat || is_rfc1918_172 || is_rfc1918_192
}

const fn is_forbidden_v6(ip: Ipv6Addr, allow_loopback_and_private: bool) -> bool {
    if let Some(mapped_v4) = ip.to_ipv4_mapped() {
        return is_forbidden_v4(mapped_v4, allow_loopback_and_private);
    }
    let [s0, ..] = ip.segments();
    let is_link_local = (s0 & 0xffc0) == 0xfe80; // fe80::/10
    if ip.is_unspecified() || ip.is_multicast() || is_link_local {
        return true;
    }
    if allow_loopback_and_private {
        return false;
    }
    let is_ula = (s0 & 0xfe00) == 0xfc00; // fc00::/7
    ip.is_loopback() || is_ula
}

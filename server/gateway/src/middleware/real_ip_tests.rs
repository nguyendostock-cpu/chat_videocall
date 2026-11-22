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
    let from_trusted = extract_client_ip(Some(IpAddr::V4(Ipv4Addr::LOCALHOST)), &headers, &trusted);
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

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use axum::http::{HeaderMap, HeaderValue};

use chat_common::error::ErrorCode;

use super::{
    IpCidr, PROXY_V2_SIGNATURE, TrustedProxies, extract_client_ip, parse_proxy_protocol_v1,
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

#[test]
fn trusted_proxies_parse_csv_matches_docker_ipv4_and_ipv6_cidrs_and_single_ips() {
    // Arrange
    let trusted = TrustedProxies::parse_csv(
        "127.0.0.1/32, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, ::1, fc00::/7",
    )
    .expect("valid CIDR CSV");

    let mut headers = HeaderMap::new();
    headers.insert(
        "x-forwarded-for",
        HeaderValue::from_static("198.51.100.88, 172.18.0.5"),
    );

    // Act
    let client_via_docker = extract_client_ip(
        Some(IpAddr::V4(Ipv4Addr::new(172, 18, 0, 5))),
        &headers,
        &trusted,
    );

    // Assert: Docker bridge 172.18.0.5 matches 172.16.0.0/12
    assert!(trusted.is_trusted(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    assert!(trusted.is_trusted(IpAddr::V4(Ipv4Addr::new(172, 18, 0, 5))));
    assert!(trusted.is_trusted(IpAddr::V4(Ipv4Addr::new(172, 31, 255, 254))));
    assert!(!trusted.is_trusted(IpAddr::V4(Ipv4Addr::new(172, 32, 0, 1))));
    assert!(trusted.is_trusted(IpAddr::V4(Ipv4Addr::new(10, 42, 0, 9))));
    assert!(trusted.is_trusted(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    assert!(trusted.is_trusted(IpAddr::V6("fd12:3456:789a::1".parse().unwrap())));
    assert!(!trusted.is_trusted(IpAddr::V6("fe80::1".parse().unwrap())));
    assert!(!trusted.is_trusted(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10))));
    assert_eq!(
        client_via_docker,
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 88))
    );
}

#[test]
fn ip_cidr_supports_zero_prefix_and_rejects_invalid_prefixes() {
    // Arrange & Act
    let any_v4 = IpCidr::parse("0.0.0.0/0").expect("/0 v4");
    let any_v6 = IpCidr::parse("::/0").expect("/0 v6");
    let invalid_cases = [
        "10.0.0.0/33",
        "fc00::/129",
        "10.0.0.0/",
        "10.0.0.0/-1",
        "10.0.0.0/+8",
        "10.0.0.0/abc",
        "not-an-ip/24",
        "10.0.0.0/8/16",
    ];

    // Assert
    assert!(any_v4.contains(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 55))));
    assert!(!any_v4.contains(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    assert!(any_v6.contains(IpAddr::V6("2001:db8::1".parse().unwrap())));
    assert!(!any_v6.contains(IpAddr::V4(Ipv4Addr::LOCALHOST)));

    for bad in invalid_cases {
        let err = TrustedProxies::parse_csv(bad).unwrap_err();
        assert_eq!(err.error_code(), ErrorCode::InvalidInput, "case: {bad}");
    }
}

#[test]
fn trusted_proxies_parse_csv_empty_falls_back_to_loopback_only() {
    // Arrange & Act
    let trusted = TrustedProxies::parse_csv(" ,  , ").expect("empty CSV fallback");

    // Assert
    assert_eq!(trusted, TrustedProxies::loopback_only());
}

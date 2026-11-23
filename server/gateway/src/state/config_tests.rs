//! Unit tests for [`GatewayConfig`] environment alias resolution & CIDR proxy parsing (`HRK-G3-P2-02`).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;

use chat_common::error::ErrorCode;

use super::GatewayConfig;

fn env_lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |key: &str| map.get(key).cloned()
}

#[test]
fn gateway_config_from_lookup_accepts_compose_and_dotenv_example_aliases() {
    // Arrange
    let lookup = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("GATEWAY_LISTEN_ADDR", "127.0.0.1:18080"),
        ("METRICS_LISTEN_ADDR", "127.0.0.1:19091"),
        (
            "JWT_ED25519_PRIVATE_KEY_PEM",
            "-----BEGIN PRIVATE KEY-----\nTEST_PRIV\n-----END PRIVATE KEY-----",
        ),
        (
            "JWT_ED25519_PUBLIC_KEY_PEM",
            "-----BEGIN PUBLIC KEY-----\nTEST_PUB\n-----END PUBLIC KEY-----",
        ),
        ("LOCAL_FS_MEDIA_DIR", "/var/lib/chat-server/media"),
        (
            "TRUSTED_PROXY_CIDRS",
            "127.0.0.1/32,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,fc00::/7",
        ),
    ]);

    // Act
    let cfg = GatewayConfig::from_lookup(&lookup).expect("load gateway config via aliases");

    // Assert
    assert_eq!(
        cfg.http_bind_addr,
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 18_080)
    );
    assert_eq!(
        cfg.metrics_bind_addr,
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 19_091)
    );
    assert_eq!(
        cfg.jwt_private_pem.as_ref().map(|p| p.expose().as_str()),
        Some("-----BEGIN PRIVATE KEY-----\nTEST_PRIV\n-----END PRIVATE KEY-----")
    );
    assert_eq!(
        cfg.jwt_public_pem.as_deref(),
        Some("-----BEGIN PUBLIC KEY-----\nTEST_PUB\n-----END PUBLIC KEY-----")
    );
    assert_eq!(
        cfg.local_media_dir,
        PathBuf::from("/var/lib/chat-server/media")
    );
    assert!(
        cfg.trusted_proxies
            .is_trusted(IpAddr::V4(Ipv4Addr::new(172, 18, 0, 5)))
    );
    assert!(
        cfg.trusted_proxies
            .is_trusted(IpAddr::V6("fd00::1".parse().unwrap()))
    );
    assert!(
        !cfg.trusted_proxies
            .is_trusted(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9)))
    );
}

#[test]
fn gateway_config_from_lookup_respects_alias_precedence_order() {
    // Arrange
    let lookup_primary = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("HTTP_BIND_ADDR", "127.0.0.1:8081"),
        ("GATEWAY_BIND_ADDR", "127.0.0.1:8082"),
        ("GATEWAY_LISTEN_ADDR", "127.0.0.1:8083"),
        ("METRICS_BIND_ADDR", "127.0.0.1:9092"),
        ("METRICS_LISTEN_ADDR", "127.0.0.1:9093"),
        ("JWT_PRIVATE_PEM", "PRIMARY_PRIV"),
        ("JWT_ED25519_PRIVATE_KEY_PEM", "ALIAS_PRIV"),
        ("JWT_PUBLIC_PEM", "PRIMARY_PUB"),
        ("JWT_ED25519_PUBLIC_KEY_PEM", "ALIAS_PUB"),
        ("LOCAL_MEDIA_DIR", "/primary/media"),
        ("LOCAL_FS_MEDIA_DIR", "/alias/media"),
        ("TRUSTED_PROXIES", "10.1.2.3"),
        ("TRUSTED_PROXY_CIDRS", "172.16.0.0/12"),
    ]);
    let lookup_mid = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("GATEWAY_BIND_ADDR", "127.0.0.1:8082"),
        ("GATEWAY_LISTEN_ADDR", "127.0.0.1:8083"),
    ]);

    // Act
    let primary = GatewayConfig::from_lookup(&lookup_primary).expect("primary precedence");
    let mid = GatewayConfig::from_lookup(&lookup_mid).expect("middle precedence");

    // Assert
    assert_eq!(primary.http_bind_addr.port(), 8081);
    assert_eq!(mid.http_bind_addr.port(), 8082);
    assert_eq!(primary.metrics_bind_addr.port(), 9092);
    assert_eq!(
        primary
            .jwt_private_pem
            .as_ref()
            .map(|p| p.expose().as_str()),
        Some("PRIMARY_PRIV")
    );
    assert_eq!(primary.jwt_public_pem.as_deref(), Some("PRIMARY_PUB"));
    assert_eq!(primary.local_media_dir, PathBuf::from("/primary/media"));
    assert!(
        primary
            .trusted_proxies
            .is_trusted(IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3)))
    );
    assert!(
        !primary
            .trusted_proxies
            .is_trusted(IpAddr::V4(Ipv4Addr::new(172, 18, 0, 5)))
    );
    assert!(
        !primary
            .trusted_proxies
            .is_trusted(IpAddr::V6(Ipv6Addr::LOCALHOST))
    );
}

#[test]
fn gateway_config_from_lookup_rejects_half_configured_jwt_pem_and_bad_cidr() {
    // Arrange
    let half_jwt = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("JWT_ED25519_PRIVATE_KEY_PEM", "ONLY_PRIVATE"),
    ]);
    let bad_cidr = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("TRUSTED_PROXY_CIDRS", "172.16.0.0/99"),
    ]);

    // Act
    let jwt_err = GatewayConfig::from_lookup(&half_jwt).unwrap_err();
    let cidr_err = GatewayConfig::from_lookup(&bad_cidr).unwrap_err();

    // Assert
    assert_eq!(jwt_err.error_code(), ErrorCode::InvalidInput);
    assert_eq!(cidr_err.error_code(), ErrorCode::InvalidInput);
}

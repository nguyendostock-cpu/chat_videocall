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

#[test]
fn gateway_config_from_lookup_loads_sfu_config() {
    // Arrange
    let valid_lookup = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("SFU_ENABLED", "true"),
        ("SFU_SIGNALING_ENDPOINT", "wss://chat.example.com/v1/ws"),
        ("SFU_ANNOUNCED_IP", "198.51.100.42"),
        ("SFU_WORKER_COUNT", "3"),
        ("SFU_MAX_ROOMS", "12"),
        ("SFU_MAX_PARTICIPANTS_PER_ROOM", "24"),
        ("SFU_JOIN_TOKEN_TTL_SECS", "999"),
        ("SFU_EMPTY_ROOM_TIMEOUT_SECS", "90"),
        ("SFU_UDP_PORT_MIN", "42000"),
        ("SFU_UDP_PORT_MAX", "42999"),
    ]);

    // Act
    let cfg = GatewayConfig::from_lookup(&valid_lookup).expect("load gateway sfu config");

    // Assert
    assert!(cfg.sfu.enabled);
    assert_eq!(cfg.sfu.signaling_endpoint, "wss://chat.example.com/v1/ws");
    assert_eq!(cfg.sfu.announced_ip, "198.51.100.42");
    assert_eq!(cfg.sfu.worker_count, 3);
    assert_eq!(cfg.sfu.max_rooms, 12);
    assert_eq!(cfg.sfu.max_participants_per_room, 16);
    assert_eq!(cfg.sfu.join_token_ttl_secs, 300);
    assert_eq!(cfg.sfu.empty_room_timeout_secs, 90);
    assert_eq!(cfg.sfu.udp_port_min, 42_000);
    assert_eq!(cfg.sfu.udp_port_max, 42_999);
}

#[test]
fn gateway_config_from_lookup_redacts_sfu_secret_and_rejects_bad_ports() {
    // Arrange
    let secret_lookup = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("SFU_SIGNING_SECRET", "GATEWAY_SFU_SECRET_ABC"),
    ]);
    let bad_ports = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("SFU_UDP_PORT_MIN", "45000"),
        ("SFU_UDP_PORT_MAX", "44000"),
    ]);

    // Act
    let cfg = GatewayConfig::from_lookup(&secret_lookup).expect("load gateway sfu secret");
    let debug_str = format!("{cfg:?}");
    let err = GatewayConfig::from_lookup(&bad_ports).unwrap_err();

    // Assert
    assert!(!debug_str.contains("GATEWAY_SFU_SECRET_ABC"));
    assert!(debug_str.contains("[REDACTED]"));
    assert_eq!(err.error_code(), ErrorCode::InvalidInput);
}

#[test]
fn gateway_config_build_sfu_token_signer_supports_secret_and_jwt_seed_fallback() {
    // Arrange 1: explicit SFU_SIGNING_SECRET takes precedence
    let with_secret = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("SFU_SIGNING_SECRET", "SFU_STATIC_SECRET_XYZ"),
    ]);
    let cfg_secret = GatewayConfig::from_lookup(&with_secret).expect("cfg with secret");
    let signer_secret = cfg_secret.build_sfu_token_signer().expect("signer secret");
    assert!(signer_secret.to_verifier().is_ok());

    // Arrange 2: empty SFU_SIGNING_SECRET falls back to gateway Ed25519 JWT_ED25519_SEED_HEX
    let seed_hex = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let seed_pairs = [
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("JWT_ED25519_SEED_HEX", seed_hex),
    ];
    let with_jwt_seed = env_lookup(&seed_pairs);
    let cfg_seed = GatewayConfig::from_lookup(&with_jwt_seed).expect("cfg with seed");
    let signer_seed = cfg_seed.build_sfu_token_signer().expect("signer seed");
    assert!(signer_seed.to_verifier().is_ok());
}

#[test]
fn gateway_config_from_lookup_parses_and_trims_s3_public_endpoint() {
    // Arrange
    let with_public = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("S3_ENDPOINT", "http://127.0.0.1:9000"),
        ("S3_PUBLIC_ENDPOINT", "  http://192.168.1.50:9000  "),
        ("S3_ACCESS_KEY_ID", "minioadmin"),
        ("S3_SECRET_ACCESS_KEY", "secret"),
    ]);
    let with_blank_public = env_lookup(&[
        (
            "DATABASE_URL",
            "postgres://chat_app:secret@127.0.0.1:5432/chat_videocall",
        ),
        ("S3_ENDPOINT", "http://127.0.0.1:9000"),
        ("S3_PUBLIC_ENDPOINT", "   "),
        ("S3_ACCESS_KEY_ID", "minioadmin"),
        ("S3_SECRET_ACCESS_KEY", "secret"),
    ]);

    // Act
    let cfg_public = GatewayConfig::from_lookup(&with_public).expect("s3 with public endpoint");
    let cfg_blank =
        GatewayConfig::from_lookup(&with_blank_public).expect("s3 with blank public endpoint");

    // Assert
    let s3_public = cfg_public.s3.expect("s3 config present");
    assert_eq!(
        s3_public.public_endpoint.as_deref(),
        Some("http://192.168.1.50:9000")
    );
    let s3_blank = cfg_blank.s3.expect("s3 config present");
    assert_eq!(s3_blank.public_endpoint, None);
}

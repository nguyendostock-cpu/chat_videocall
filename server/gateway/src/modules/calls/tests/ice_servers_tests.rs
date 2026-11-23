//! Unit tests for TURN SSRF peer-IP guard and `GET /api/v1/calls/ice-servers`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::Value;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::config::TurnServerConfig;
use chat_common::error::ErrorCode;
use chat_common::security::Redacted;

use super::super::{build_ice_servers_response, is_forbidden_turn_peer_ip, turn_hmac_sha1_base64};
use super::fixtures::build_harness;

#[test]
fn ssrf_guard_blocks_all_internal_and_special_ranges_and_allows_public_ips() {
    // Arrange
    let forbidden: &[IpAddr] = &[
        IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        IpAddr::V4(Ipv4Addr::new(0, 12, 34, 56)),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 127, 255, 254)),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 31, 255, 254)),
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::BROADCAST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        IpAddr::V6("fc00::1".parse().unwrap()),
        IpAddr::V6("fd12:3456:789a::1".parse().unwrap()),
        IpAddr::V6("fe80::1".parse().unwrap()),
        IpAddr::V6("ff02::1".parse().unwrap()),
        IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
        IpAddr::V6("::ffff:10.0.0.5".parse().unwrap()),
    ];
    let allowed: &[IpAddr] = &[
        IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
        IpAddr::V4(Ipv4Addr::new(100, 128, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 32, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 10)),
        IpAddr::V6("2606:4700:4700::1111".parse().unwrap()),
    ];

    // Act & Assert
    for ip in forbidden {
        assert!(
            is_forbidden_turn_peer_ip(*ip),
            "expected {ip} to be blocked"
        );
    }
    for ip in allowed {
        assert!(
            !is_forbidden_turn_peer_ip(*ip),
            "expected {ip} to be allowed"
        );
    }
}

#[test]
fn build_ice_servers_clamps_ttl_and_redacts_credential_in_debug() {
    // Arrange
    let cfg = TurnServerConfig {
        shared_secret: Some(Redacted::new("test-turn-secret".to_owned())),
        domain: "turn.example.org".to_owned(),
        realm: "turn.example.org".to_owned(),
        ttl_secs: 3_600,
        max_bps: 3_000_000,
    };
    let uid = Uuid::now_v7();

    // Act
    let resp = build_ice_servers_response(&cfg, uid, 1_700_000_000).unwrap();
    let missing_err =
        build_ice_servers_response(&TurnServerConfig::default(), uid, 1_700_000_000).unwrap_err();

    // Assert
    assert_eq!(resp.ttl_secs, 43_200);
    assert_eq!(resp.ice_servers.len(), 2);
    assert_eq!(resp.ice_servers[0].urls, vec!["stun:turn.example.org:3478"]);
    assert_eq!(
        resp.ice_servers[1].urls,
        vec![
            "turn:turn.example.org:3478?transport=udp",
            "turn:turn.example.org:3478?transport=tcp",
            "turns:turn.example.org:443?transport=tcp",
        ]
    );
    let expected_user = format!("1700043200:{uid}");
    assert_eq!(
        resp.ice_servers[1].username.as_deref(),
        Some(expected_user.as_str())
    );
    let expected_cred = turn_hmac_sha1_base64("test-turn-secret", &expected_user);
    assert_eq!(
        resp.ice_servers[1].credential.as_deref(),
        Some(expected_cred.as_str())
    );
    let dbg_out = format!("{resp:?}");
    assert!(!dbg_out.contains(&expected_cred));
    assert!(dbg_out.contains("[REDACTED]"));
    assert_eq!(missing_err.error_code(), ErrorCode::ServiceUnavailable);
}

#[tokio::test]
async fn get_ice_servers_returns_valid_credentials_and_enforces_10_per_min_gcra() {
    // Arrange
    let (app, token, user_id, now_unix) = build_harness(Some("prod-turn-secret-123"));

    // Act 1: first request succeeds and verifies HMAC
    let req = Request::builder()
        .uri("/api/v1/calls/ice-servers")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();

    // Assert 1
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["ttl_secs"], 43_200);
    let expected_username = format!("{}:{user_id}", now_unix + 43_200);
    assert_eq!(body["ice_servers"][1]["username"], expected_username);
    assert_eq!(
        body["ice_servers"][1]["credential"],
        turn_hmac_sha1_base64("prod-turn-secret-123", &expected_username)
    );

    // Act & Assert 2: consume remaining 9 tokens, 11th request hits 429 RATE_LIMITED
    for _ in 0..9 {
        let r = Request::builder()
            .uri("/api/v1/calls/ice-servers")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(r).await.unwrap().status(),
            StatusCode::OK
        );
    }
    let throttled_req = Request::builder()
        .uri("/api/v1/calls/ice-servers")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let throttled = app.oneshot(throttled_req).await.unwrap();
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
}

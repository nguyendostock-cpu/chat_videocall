//! Live PG18 integration tests for `GET /api/v1/calls/ice-servers`, TURN HMAC-SHA1 credentials,
//! `10/m` GCRA rate limiting, session revocation `401`, and SSRF peer IP checks (`WP-19a`, `US-018`, `US-037`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use reqwest::Client;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

use chat_common::security::Redacted;
use chat_gateway::app::{RunningGateway, run_migrations};
use chat_gateway::modules::calls::{is_forbidden_turn_peer_ip, turn_hmac_sha1_base64};
use chat_gateway::state::{AppState, GatewayConfig};

use common::{database_url_from_env, require_live_services};

const TEST_TURN_SECRET: &str = "wp19a_turn_hmac_secret_2026";
const TEST_TURN_DOMAIN: &str = "turn.wp19a.test";
const TEST_TURN_TTL_SECS: u64 = 43_200;

struct CallsTestServer {
    running: RunningGateway,
    http: Client,
    base_url: String,
    _media_dir: TempDir,
}

async fn spawn_calls_gateway() -> Option<CallsTestServer> {
    let Some(db_url) = database_url_from_env() else {
        assert!(
            !require_live_services(),
            "TEST_REQUIRE_LIVE_DB=1 requires DATABASE_URL or TEST_DATABASE_URL"
        );
        return None;
    };
    let pool = match PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&db_url)
        .await
    {
        Ok(p) => p,
        Err(err) => {
            assert!(
                !require_live_services(),
                "TEST_REQUIRE_LIVE_DB=1 but PostgreSQL is unreachable: {err}"
            );
            return None;
        }
    };
    run_migrations(&pool).await.expect("run migrations");

    let media_dir = TempDir::new().expect("temp dir");
    let http_listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind http");
    let metrics_listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind metrics");
    let http_addr = http_listener.local_addr().unwrap();

    let mut cfg = GatewayConfig::for_testing(db_url, media_dir.path().to_path_buf());
    cfg.public_base_url = format!("http://{http_addr}");
    cfg.graceful_shutdown_timeout = Duration::from_secs(2);
    cfg.turn.shared_secret = Some(Redacted::new(TEST_TURN_SECRET.to_owned()));
    TEST_TURN_DOMAIN.clone_into(&mut cfg.turn.domain);
    cfg.turn.ttl_secs = TEST_TURN_TTL_SECS;

    let state = AppState::build(pool, &cfg).await.expect("build AppState");
    let running = RunningGateway::start(state, &cfg, http_listener, metrics_listener, false, false)
        .await
        .expect("start RunningGateway");
    let http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("http client");

    Some(CallsTestServer {
        running,
        http,
        base_url: format!("http://{http_addr}"),
        _media_dir: media_dir,
    })
}

async fn register_user(srv: &CallsTestServer, prefix: &str) -> (Uuid, String) {
    let suffix = &Uuid::now_v7().simple().to_string()[20..];
    let username = format!("{prefix}_{suffix}");
    let resp = srv
        .http
        .post(format!("{}/api/v1/auth/register", srv.base_url))
        .json(&json!({
            "username": username,
            "email": format!("{username}@example.test"),
            "password": format!("Str0ng!Pass_{suffix}"),
            "display_name": format!("Calls {prefix}"),
            "device_name": "Calls Harness",
            "platform": "LINUX",
            "app_version": "0.2.0-test",
            "invite_code": null
        }))
        .send()
        .await
        .expect("POST /auth/register");
    assert_eq!(resp.status(), 201);
    let body: Value = resp.json().await.unwrap();
    let user_id = Uuid::parse_str(body["user"]["id"].as_str().unwrap()).unwrap();
    let token = body["access_token"].as_str().unwrap().to_owned();
    (user_id, token)
}

async fn fetch_ice_servers(srv: &CallsTestServer, token: &str) -> (u16, Value) {
    let resp = srv
        .http
        .get(format!("{}/api/v1/calls/ice-servers", srv.base_url))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("GET /api/v1/calls/ice-servers");
    let status = resp.status().as_u16();
    let body: Value = resp.json().await.expect("parse ice-servers JSON");
    (status, body)
}

fn assert_valid_ice_servers_payload(body: &Value, user_id: Uuid) {
    assert_eq!(body["ttl_secs"], json!(TEST_TURN_TTL_SECS));
    let servers = body["ice_servers"].as_array().expect("ice_servers array");
    assert_eq!(servers.len(), 2);

    let stun = &servers[0];
    assert_eq!(
        stun["urls"],
        json!([format!("stun:{TEST_TURN_DOMAIN}:3478")])
    );
    assert!(stun.get("username").is_none());
    assert!(stun.get("credential").is_none());

    let turn = &servers[1];
    assert_eq!(
        turn["urls"],
        json!([
            format!("turn:{TEST_TURN_DOMAIN}:3478?transport=udp"),
            format!("turn:{TEST_TURN_DOMAIN}:3478?transport=tcp"),
            format!("turns:{TEST_TURN_DOMAIN}:443?transport=tcp"),
        ])
    );
    let username = turn["username"].as_str().expect("TURN username");
    let credential = turn["credential"].as_str().expect("TURN credential");
    let (exp_str, uid_str) = username.split_once(':').expect("expiry:user_id format");
    assert_eq!(uid_str, user_id.to_string());
    let exp_secs: i64 = exp_str.parse().expect("numeric expiry");
    assert!(exp_secs > chrono::Utc::now().timestamp());
    assert_eq!(
        credential,
        turn_hmac_sha1_base64(TEST_TURN_SECRET, username)
    );
}

#[tokio::test]
async fn ice_servers_hmac_gcra_10_per_min_and_revoked_session_live_pg() {
    // Arrange
    let Some(srv) = spawn_calls_gateway().await else {
        return;
    };
    let (alice_id, alice_token) = register_user(&srv, "ice_a").await;
    let (_bob_id, bob_token) = register_user(&srv, "ice_b").await;

    // Act 1: 10 requests succeed and return valid STUN/TURN/TURN-TLS + HMAC-SHA1 credential
    for idx in 0..10 {
        let (status, body) = fetch_ice_servers(&srv, &alice_token).await;
        assert_eq!(status, 200, "request #{idx} failed: {body}");
        if idx == 0 {
            assert_valid_ice_servers_payload(&body, alice_id);
        }
    }

    // Act 2: 11th request hits GCRA 10/m -> 429 RATE_LIMITED
    let (status_11, body_11) = fetch_ice_servers(&srv, &alice_token).await;
    assert_eq!(status_11, 429);
    assert_eq!(body_11["error_code"], json!("RATE_LIMITED"));

    // Act 3: Revoked session returns 401 SESSION_REVOKED immediately
    let logout = srv
        .http
        .post(format!("{}/api/v1/auth/logout", srv.base_url))
        .header("authorization", format!("Bearer {bob_token}"))
        .json(&json!({}))
        .send()
        .await
        .expect("POST /auth/logout");
    assert_eq!(logout.status(), 204);

    let (revoked_status, revoked_body) = fetch_ice_servers(&srv, &bob_token).await;
    assert_eq!(revoked_status, 401);
    assert_eq!(revoked_body["error_code"], json!("SESSION_REVOKED"));

    let _ = srv.running.shutdown("TEST_TEARDOWN").await;
}

#[test]
fn turn_ssrf_guard_blocks_private_internal_and_allows_public_ips() {
    let forbidden_ips = [
        IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::BROADCAST),
        IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6("fc00::1".parse().unwrap()),
        IpAddr::V6("fe80::1".parse().unwrap()),
        IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
        IpAddr::V6("::ffff:169.254.169.254".parse().unwrap()),
    ];
    for ip in forbidden_ips {
        assert!(
            is_forbidden_turn_peer_ip(ip),
            "expected SSRF range {ip} to be forbidden"
        );
    }

    let allowed_ips = [
        IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
        IpAddr::V6("2606:4700:4700::1111".parse().unwrap()),
    ];
    for ip in allowed_ips {
        assert!(
            !is_forbidden_turn_peer_ip(ip),
            "expected public IP {ip} to be allowed"
        );
    }
}

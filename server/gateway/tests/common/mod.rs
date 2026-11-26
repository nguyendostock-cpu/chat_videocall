//! Shared hermetic integration test harness targeting live `PostgreSQL` 18 + `MinIO` (`WP-09`).

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

pub(crate) mod push_signaling_fixtures;
pub(crate) mod sfu_live_fixtures;
pub(crate) mod ws_client;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::OnceCell;
use uuid::Uuid;

use chat_common::security::Redacted;
use chat_common::storage::S3StorageConfig;
use chat_gateway::app::{RunningGateway, run_migrations};
use chat_gateway::state::{AppState, GatewayConfig};

static MIGRATIONS_ONCE: OnceCell<()> = OnceCell::const_new();
static PARTITIONS_ONCE: OnceCell<()> = OnceCell::const_new();

/// Registered test user session fixture returned by [`TestGateway::register_user`].
#[derive(Debug, Clone)]
pub(crate) struct TestUser {
    pub(crate) user_id: Uuid,
    pub(crate) device_id: Uuid,
    pub(crate) username: String,
    pub(crate) email: String,
    pub(crate) password: String,
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
}

/// Live hermetic `chat-gateway` server bound to ephemeral `127.0.0.1:0` ports.
pub(crate) struct TestGateway {
    pub(crate) running: RunningGateway,
    pub(crate) http: Client,
    pub(crate) base_url: String,
    pub(crate) metrics_url: String,
    pub(crate) s3_enabled: bool,
    _media_dir: TempDir,
}

#[derive(Debug, Deserialize)]
struct RegisterResp {
    user: RegisterUserResp,
    device_id: Uuid,
    access_token: String,
    refresh_token: String,
}

#[derive(Debug, Deserialize)]
struct RegisterUserResp {
    id: Uuid,
    username: String,
    email: String,
}

/// Returns `true` when `TEST_REQUIRE_LIVE_DB` mandates hard-failing if PG18/`MinIO` is unreachable.
pub(crate) fn require_live_services() -> bool {
    std::env::var("TEST_REQUIRE_LIVE_DB")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Resolves `TEST_DATABASE_URL` or `DATABASE_URL` from environment.
pub(crate) fn database_url_from_env() -> Option<String> {
    std::env::var("TEST_DATABASE_URL")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// Resolves optional S3/`MinIO` config from `TEST_S3_ENDPOINT` / `S3_ENDPOINT`.
pub(crate) fn s3_config_from_env() -> Option<S3StorageConfig> {
    let endpoint = std::env::var("TEST_S3_ENDPOINT")
        .or_else(|_| std::env::var("S3_ENDPOINT"))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())?;
    let public_endpoint = std::env::var("TEST_S3_PUBLIC_ENDPOINT")
        .or_else(|_| std::env::var("S3_PUBLIC_ENDPOINT"))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let bucket = std::env::var("S3_BUCKET").unwrap_or_else(|_| "chat-media".to_owned());
    let access_key_id =
        std::env::var("S3_ACCESS_KEY_ID").unwrap_or_else(|_| "minioadmin".to_owned());
    let secret_access_key = std::env::var("S3_SECRET_ACCESS_KEY")
        .unwrap_or_else(|_| "CHANGE_ME_MINIO_SECRET".to_owned());
    Some(S3StorageConfig {
        endpoint,
        public_endpoint,
        region: std::env::var("S3_REGION").unwrap_or_else(|_| "us-east-1".to_owned()),
        bucket,
        access_key_id: Redacted::new(access_key_id),
        secret_access_key: Redacted::new(secret_access_key),
        path_style: true,
    })
}

async fn connect_and_migrate(db_url: &str) -> Option<sqlx::PgPool> {
    let pool = match PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(10))
        .connect(db_url)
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
    MIGRATIONS_ONCE
        .get_or_init(|| async {
            run_migrations(&pool)
                .await
                .expect("run embedded server/migrations");
        })
        .await;
    Some(pool)
}

fn build_test_config(
    db_url: String,
    http_addr: SocketAddr,
    media_dir: &TempDir,
    use_s3: bool,
) -> Option<(GatewayConfig, bool)> {
    let mut cfg = GatewayConfig::for_testing(db_url, media_dir.path().to_path_buf());
    cfg.public_base_url = format!("http://{http_addr}");
    cfg.graceful_shutdown_timeout = Duration::from_secs(2);
    if !use_s3 {
        return Some((cfg, false));
    }
    if let Some(s3) = s3_config_from_env() {
        cfg.s3 = Some(s3);
        return Some((cfg, true));
    }
    assert!(
        !require_live_services(),
        "TEST_REQUIRE_LIVE_DB=1 requires S3_ENDPOINT for S3 media tests"
    );
    None
}

/// Spawns a live hermetic `chat-gateway` against PG18 (and optionally `MinIO` S3).
pub(crate) async fn spawn_test_gateway(use_s3: bool) -> Option<TestGateway> {
    let Some(db_url) = database_url_from_env() else {
        assert!(
            !require_live_services(),
            "TEST_REQUIRE_LIVE_DB=1 requires DATABASE_URL or TEST_DATABASE_URL"
        );
        return None;
    };
    let pool = connect_and_migrate(&db_url).await?;
    let media_dir = TempDir::new().expect("temp media dir");
    let http_listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind ephemeral http");
    let metrics_listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind ephemeral metrics");
    let http_addr = http_listener.local_addr().expect("http local_addr");
    let metrics_addr = metrics_listener.local_addr().expect("metrics local_addr");
    let (cfg, s3_enabled) = build_test_config(db_url, http_addr, &media_dir, use_s3)?;

    let mut state = AppState::build(pool, &cfg)
        .await
        .expect("build live AppState");
    // Isolate LocalFsStorage upload streaming tests from arbitrary developer/CI host disk fill %.
    state.media.disk_probe = std::sync::Arc::new(chat_sync_engine::ttl_gc::NoopDiskUsageProbe);
    let ttl_gc = std::sync::Arc::clone(&state.ttl_gc);
    PARTITIONS_ONCE
        .get_or_init(|| async move {
            let _ = ttl_gc.run_cycle().await;
        })
        .await;

    let running = RunningGateway::start(state, &cfg, http_listener, metrics_listener, false, false)
        .await
        .expect("start RunningGateway");
    let http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("build reqwest test client");

    Some(TestGateway {
        running,
        http,
        base_url: format!("http://{http_addr}"),
        metrics_url: format!("http://{metrics_addr}"),
        s3_enabled,
        _media_dir: media_dir,
    })
}

impl TestGateway {
    /// Registers a unique hermetic user with a strong password and returns their session tokens.
    pub(crate) async fn register_user(&self, prefix: &str) -> TestUser {
        let suffix = &Uuid::now_v7().simple().to_string()[20..];
        let username = format!("{prefix}_{suffix}");
        let email = format!("{username}@example.test");
        let password = format!("Str0ng!Pass_{suffix}");

        let resp = self
            .http
            .post(format!("{}/api/v1/auth/register", self.base_url))
            .json(&json!({
                "username": username,
                "email": email,
                "password": password,
                "display_name": format!("Test {prefix}"),
                "device_name": "Integration Harness",
                "platform": "LINUX",
                "app_version": "0.1.0-test",
                "invite_code": null
            }))
            .send()
            .await
            .expect("POST /api/v1/auth/register");

        let status = resp.status();
        let text = resp.text().await.expect("read register body");
        assert_eq!(status, 201, "register failed: {text}");
        let parsed: RegisterResp = serde_json::from_str(&text).expect("parse register json");

        TestUser {
            user_id: parsed.user.id,
            device_id: parsed.device_id,
            username: parsed.user.username,
            email: parsed.user.email,
            password,
            access_token: parsed.access_token,
            refresh_token: parsed.refresh_token,
        }
    }

    /// Formats a `Bearer <token>` Authorization header value.
    pub(crate) fn bearer(token: &str) -> String {
        format!("Bearer {token}")
    }

    /// Gracefully shuts down the test gateway and closes its `PgPool`.
    pub(crate) async fn shutdown(self) {
        let _ = self.running.shutdown("TEST_TEARDOWN").await;
    }
}

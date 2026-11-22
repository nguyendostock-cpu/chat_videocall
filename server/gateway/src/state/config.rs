//! Startup configuration loader for `chat-gateway` (`WP-09`).

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use rand::Rng as _;
use tracing::warn;

use chat_common::config::RuntimeConfig;
use chat_common::error::AppError;
use chat_common::security::{Ed25519JwtCodec, Redacted};
use chat_common::storage::S3StorageConfig;

#[cfg(unix)]
use crate::admin_socket::DEFAULT_ADMIN_UNIX_SOCKET;
#[cfg(not(unix))]
use crate::admin_socket::DEFAULT_ADMIN_WINDOWS_ADDR;
use crate::middleware::TrustedProxies;
use crate::ws::DEFAULT_GRACEFUL_SHUTDOWN_TIMEOUT;

/// Default public HTTP/2 + WSS bind address (`system-architecture.md` §2.2).
pub const DEFAULT_HTTP_BIND_ADDR: SocketAddr =
    SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8080);
/// Default loopback-only `OpenMetrics` bind address (`api-design.md` §3.2 G).
pub const DEFAULT_METRICS_BIND_ADDR: SocketAddr =
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 9091);
/// Default `PostgreSQL` connection pool cap for 2 GB VPS (`system-architecture.md` §2.2).
pub const DEFAULT_DB_MAX_CONNECTIONS: u32 = 20;
/// Default background TTL GC cadence (1 hour).
pub const DEFAULT_TTL_GC_INTERVAL: Duration = Duration::from_secs(3_600);
/// Default JWT issuer string.
pub const DEFAULT_JWT_ISSUER: &str = "chat-gateway";
/// Default JWT audience string.
pub const DEFAULT_JWT_AUDIENCE: &str = "chat-client";

/// Static startup and runtime configuration for the `chat-gateway` modular monolith.
#[derive(Clone)]
pub struct GatewayConfig {
    pub http_bind_addr: SocketAddr,
    pub metrics_bind_addr: SocketAddr,
    pub admin_socket_addr: String,
    pub database_url: Redacted<String>,
    pub db_max_connections: u32,
    pub jwt_seed: Option<Redacted<[u8; 32]>>,
    pub jwt_private_pem: Option<Redacted<String>>,
    pub jwt_public_pem: Option<String>,
    pub jwt_issuer: String,
    pub jwt_audience: String,
    pub audit_log_salt: Redacted<[u8; 32]>,
    pub public_base_url: String,
    pub s3: Option<S3StorageConfig>,
    pub local_media_dir: PathBuf,
    pub trusted_proxies: TrustedProxies,
    pub runtime: RuntimeConfig,
    pub ttl_gc_interval: Duration,
    pub graceful_shutdown_timeout: Duration,
    pub run_migrations: bool,
}

impl fmt::Debug for GatewayConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayConfig")
            .field("http_bind_addr", &self.http_bind_addr)
            .field("metrics_bind_addr", &self.metrics_bind_addr)
            .field("admin_socket_addr", &self.admin_socket_addr)
            .field("database_url", &self.database_url)
            .field("db_max_connections", &self.db_max_connections)
            .field("jwt_seed", &self.jwt_seed.as_ref().map(|_| "[REDACTED]"))
            .field(
                "jwt_private_pem",
                &self.jwt_private_pem.as_ref().map(|_| "[REDACTED]"),
            )
            .field("jwt_issuer", &self.jwt_issuer)
            .field("jwt_audience", &self.jwt_audience)
            .field("audit_log_salt", &"[REDACTED]")
            .field("public_base_url", &self.public_base_url)
            .field("s3_configured", &self.s3.is_some())
            .field("local_media_dir", &self.local_media_dir)
            .field("runtime", &self.runtime)
            .field("run_migrations", &self.run_migrations)
            .finish_non_exhaustive()
    }
}

impl GatewayConfig {
    /// Loads validated gateway configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        let database_url = required_env("DATABASE_URL")?;
        let http_bind_addr = parse_socket_env(
            &["HTTP_BIND_ADDR", "GATEWAY_BIND_ADDR"],
            DEFAULT_HTTP_BIND_ADDR,
        )?;
        let metrics_bind_addr =
            parse_socket_env(&["METRICS_BIND_ADDR"], DEFAULT_METRICS_BIND_ADDR)?;
        let admin_socket_addr = default_admin_addr_from_env();
        let db_max_connections =
            parse_u32_env("DB_MAX_CONNECTIONS", DEFAULT_DB_MAX_CONNECTIONS)?.clamp(2, 100);
        let (jwt_seed, jwt_private_pem, jwt_public_pem) = parse_jwt_key_env()?;
        let audit_log_salt = parse_salt_env()?;
        let s3 = parse_s3_env()?;
        let runtime = parse_runtime_env()?;

        let cfg = Self {
            http_bind_addr,
            metrics_bind_addr,
            admin_socket_addr,
            database_url: Redacted::new(database_url),
            db_max_connections,
            jwt_seed,
            jwt_private_pem,
            jwt_public_pem,
            jwt_issuer: optional_env("JWT_ISSUER").unwrap_or_else(|| DEFAULT_JWT_ISSUER.to_owned()),
            jwt_audience: optional_env("JWT_AUDIENCE")
                .unwrap_or_else(|| DEFAULT_JWT_AUDIENCE.to_owned()),
            audit_log_salt,
            public_base_url: optional_env("PUBLIC_BASE_URL")
                .unwrap_or_else(|| format!("http://{http_bind_addr}")),
            s3,
            local_media_dir: optional_env("LOCAL_MEDIA_DIR")
                .map_or_else(|| PathBuf::from("./data/media"), PathBuf::from),
            trusted_proxies: parse_trusted_proxies_env()?,
            runtime,
            ttl_gc_interval: Duration::from_secs(
                parse_u64_env("TTL_GC_INTERVAL_SECS", DEFAULT_TTL_GC_INTERVAL.as_secs())?.max(10),
            ),
            graceful_shutdown_timeout: Duration::from_secs(
                parse_u64_env(
                    "GRACEFUL_SHUTDOWN_TIMEOUT_SECS",
                    DEFAULT_GRACEFUL_SHUTDOWN_TIMEOUT.as_secs(),
                )?
                .clamp(1, 120),
            ),
            run_migrations: parse_bool_env("RUN_MIGRATIONS", true),
        };
        cfg.runtime.validate()?;
        Ok(cfg)
    }

    /// Builds a deterministic test/embedded configuration targeting ephemeral loopback ports.
    #[must_use]
    pub fn for_testing(database_url: impl Into<String>, local_media_dir: PathBuf) -> Self {
        Self {
            http_bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            metrics_bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            admin_socket_addr: default_admin_addr(),
            database_url: Redacted::new(database_url.into()),
            db_max_connections: 8,
            jwt_seed: Some(Redacted::new([0x37_u8; 32])),
            jwt_private_pem: None,
            jwt_public_pem: None,
            jwt_issuer: DEFAULT_JWT_ISSUER.to_owned(),
            jwt_audience: DEFAULT_JWT_AUDIENCE.to_owned(),
            audit_log_salt: Redacted::new([0x5A_u8; 32]),
            public_base_url: "http://127.0.0.1:0".to_owned(),
            s3: None,
            local_media_dir,
            trusted_proxies: TrustedProxies::loopback_only(),
            runtime: RuntimeConfig {
                allow_public_signup: true,
                ..RuntimeConfig::default()
            },
            ttl_gc_interval: DEFAULT_TTL_GC_INTERVAL,
            graceful_shutdown_timeout: Duration::from_secs(5),
            run_migrations: true,
        }
    }

    /// Constructs the configured `Algorithm::EdDSA`-only [`Ed25519JwtCodec`].
    pub fn build_jwt_codec(&self) -> Result<Ed25519JwtCodec, AppError> {
        if let (Some(priv_pem), Some(pub_pem)) =
            (self.jwt_private_pem.as_ref(), self.jwt_public_pem.as_ref())
        {
            return Ed25519JwtCodec::from_pem(
                priv_pem.expose().as_bytes(),
                pub_pem.as_bytes(),
                self.jwt_issuer.clone(),
                self.jwt_audience.clone(),
            );
        }
        if let Some(seed) = self.jwt_seed.as_ref() {
            return Ok(Ed25519JwtCodec::from_seed(
                *seed.expose(),
                self.jwt_issuer.clone(),
                self.jwt_audience.clone(),
            ));
        }
        let mut ephemeral_seed = [0_u8; 32];
        rand::rng().fill_bytes(&mut ephemeral_seed);
        warn!(
            service = "gateway",
            "JWT_ED25519_SEED_HEX not set; generated ephemeral Ed25519 signing seed"
        );
        Ok(Ed25519JwtCodec::from_seed(
            ephemeral_seed,
            self.jwt_issuer.clone(),
            self.jwt_audience.clone(),
        ))
    }
}

fn default_admin_addr() -> String {
    #[cfg(unix)]
    {
        DEFAULT_ADMIN_UNIX_SOCKET.to_owned()
    }
    #[cfg(not(unix))]
    {
        DEFAULT_ADMIN_WINDOWS_ADDR.to_owned()
    }
}

fn default_admin_addr_from_env() -> String {
    optional_env("ADMIN_SOCKET_PATH")
        .or_else(|| optional_env("ADMIN_BIND_ADDR"))
        .unwrap_or_else(default_admin_addr)
}

fn required_env(name: &str) -> Result<String, AppError> {
    optional_env(name).ok_or_else(|| AppError::InvalidInput {
        message: format!("missing required environment variable {name}"),
    })
}

fn optional_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn parse_socket_env(names: &[&str], default: SocketAddr) -> Result<SocketAddr, AppError> {
    for &name in names {
        if let Some(raw) = optional_env(name) {
            return raw
                .parse::<SocketAddr>()
                .map_err(|_| AppError::InvalidInput {
                    message: format!("invalid socket address in {name}"),
                });
        }
    }
    Ok(default)
}

fn parse_u32_env(name: &str, default: u32) -> Result<u32, AppError> {
    let Some(raw) = optional_env(name) else {
        return Ok(default);
    };
    raw.parse::<u32>().map_err(|_| AppError::InvalidInput {
        message: format!("invalid integer in {name}"),
    })
}

fn parse_u64_env(name: &str, default: u64) -> Result<u64, AppError> {
    let Some(raw) = optional_env(name) else {
        return Ok(default);
    };
    raw.parse::<u64>().map_err(|_| AppError::InvalidInput {
        message: format!("invalid integer in {name}"),
    })
}

fn parse_bool_env(name: &str, default: bool) -> bool {
    let Some(raw) = optional_env(name) else {
        return default;
    };
    match raw.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => default,
    }
}

type JwtKeyTuple = (
    Option<Redacted<[u8; 32]>>,
    Option<Redacted<String>>,
    Option<String>,
);

fn parse_jwt_key_env() -> Result<JwtKeyTuple, AppError> {
    if let Some(seed_hex) = optional_env("JWT_ED25519_SEED_HEX") {
        let seed = decode_hex_32(&seed_hex, "JWT_ED25519_SEED_HEX")?;
        return Ok((Some(Redacted::new(seed)), None, None));
    }
    let priv_pem = optional_env("JWT_PRIVATE_PEM").map(Redacted::new);
    let pub_pem = optional_env("JWT_PUBLIC_PEM");
    if priv_pem.is_some() != pub_pem.is_some() {
        return Err(AppError::InvalidInput {
            message: "JWT_PRIVATE_PEM and JWT_PUBLIC_PEM must both be set".to_owned(),
        });
    }
    Ok((None, priv_pem, pub_pem))
}

fn parse_salt_env() -> Result<Redacted<[u8; 32]>, AppError> {
    if let Some(salt_hex) = optional_env("AUDIT_LOG_SALT_HEX") {
        return Ok(Redacted::new(decode_hex_32(
            &salt_hex,
            "AUDIT_LOG_SALT_HEX",
        )?));
    }
    let mut salt = [0_u8; 32];
    rand::rng().fill_bytes(&mut salt);
    Ok(Redacted::new(salt))
}

fn decode_hex_32(raw: &str, name: &str) -> Result<[u8; 32], AppError> {
    let decoded = hex::decode(raw).map_err(|_| AppError::InvalidInput {
        message: format!("{name} must be 64 hex characters"),
    })?;
    let bytes: [u8; 32] = decoded.try_into().map_err(|_| AppError::InvalidInput {
        message: format!("{name} must decode to exactly 32 bytes"),
    })?;
    Ok(bytes)
}

fn parse_s3_env() -> Result<Option<S3StorageConfig>, AppError> {
    let Some(endpoint) = optional_env("S3_ENDPOINT") else {
        return Ok(None);
    };
    let access_key_id = required_env("S3_ACCESS_KEY_ID")?;
    let secret_access_key = required_env("S3_SECRET_ACCESS_KEY")?;
    Ok(Some(S3StorageConfig {
        endpoint,
        region: optional_env("S3_REGION").unwrap_or_else(|| "us-east-1".to_owned()),
        bucket: optional_env("S3_BUCKET").unwrap_or_else(|| "chat-media".to_owned()),
        access_key_id: Redacted::new(access_key_id),
        secret_access_key: Redacted::new(secret_access_key),
        path_style: parse_bool_env("S3_PATH_STYLE", true),
    }))
}

fn parse_trusted_proxies_env() -> Result<TrustedProxies, AppError> {
    let Some(raw) = optional_env("TRUSTED_PROXIES") else {
        return Ok(TrustedProxies::loopback_only());
    };
    let mut peers = Vec::new();
    for segment in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let ip = segment
            .parse::<IpAddr>()
            .map_err(|_| AppError::InvalidInput {
                message: format!("invalid IP in TRUSTED_PROXIES: {segment}"),
            })?;
        peers.push(ip);
    }
    if peers.is_empty() {
        return Ok(TrustedProxies::loopback_only());
    }
    Ok(TrustedProxies::new(peers))
}

fn parse_runtime_env() -> Result<RuntimeConfig, AppError> {
    let mut rt = RuntimeConfig::default();
    if let Some(raw) = optional_env("SERVER_TTL_DAYS") {
        rt.server_ttl_days = raw.parse::<u16>().map_err(|_| AppError::InvalidInput {
            message: "invalid SERVER_TTL_DAYS".to_owned(),
        })?;
    }
    rt.allow_public_signup = parse_bool_env("ALLOW_PUBLIC_SIGNUP", rt.allow_public_signup);
    rt.is_draining = parse_bool_env("SERVER_DRAINING", rt.is_draining);
    if let Some(raw) = optional_env("EDIT_WINDOW_SECS") {
        rt.edit_window_secs = raw.parse::<u64>().map_err(|_| AppError::InvalidInput {
            message: "invalid EDIT_WINDOW_SECS".to_owned(),
        })?;
    }
    if let Some(raw) = optional_env("WS_CONN_SEND_CAP_BYTES") {
        rt.ws_conn_send_cap_bytes = raw.parse::<usize>().map_err(|_| AppError::InvalidInput {
            message: "invalid WS_CONN_SEND_CAP_BYTES".to_owned(),
        })?;
    }
    if let Some(raw) = optional_env("WS_GLOBAL_SEND_CAP_BYTES") {
        rt.ws_global_send_cap_bytes = raw.parse::<usize>().map_err(|_| AppError::InvalidInput {
            message: "invalid WS_GLOBAL_SEND_CAP_BYTES".to_owned(),
        })?;
    }
    if let Some(raw) = optional_env("ARGON2_MAX_CONCURRENCY") {
        rt.argon2_max_concurrency = raw.parse::<usize>().map_err(|_| AppError::InvalidInput {
            message: "invalid ARGON2_MAX_CONCURRENCY".to_owned(),
        })?;
    }
    if let Some(raw) = optional_env("WS_MSGS_PER_10S") {
        rt.ws_msgs_per_10s = raw.parse::<u32>().map_err(|_| AppError::InvalidInput {
            message: "invalid WS_MSGS_PER_10S".to_owned(),
        })?;
    }
    rt.validate()?;
    Ok(rt)
}

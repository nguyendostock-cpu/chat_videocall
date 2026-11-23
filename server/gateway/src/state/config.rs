//! Startup configuration loader for `chat-gateway` (`WP-09`, `WP-13`).

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use rand::Rng as _;
use tracing::warn;

use chat_common::config::{
    PushDispatchConfig, RuntimeConfig, TurnServerConfig, optional_env, parse_bool_lookup,
    parse_first_lookup, parse_lookup, required_lookup,
};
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
    pub turn: TurnServerConfig,
    pub push: PushDispatchConfig,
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
            .field("turn", &self.turn)
            .field("push", &self.push)
            .field("run_migrations", &self.run_migrations)
            .finish_non_exhaustive()
    }
}

impl GatewayConfig {
    /// Loads validated gateway configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        Self::from_lookup(&optional_env)
    }

    /// Loads validated gateway configuration using an injectable environment lookup closure.
    pub fn from_lookup<F>(lookup: &F) -> Result<Self, AppError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let database_url = required_lookup(lookup, "DATABASE_URL")?;
        let http_bind_addr = parse_first_lookup(
            lookup,
            &["HTTP_BIND_ADDR", "GATEWAY_BIND_ADDR"],
            DEFAULT_HTTP_BIND_ADDR,
        )?;
        let metrics_bind_addr =
            parse_lookup(lookup, "METRICS_BIND_ADDR", DEFAULT_METRICS_BIND_ADDR)?;
        let (jwt_seed, jwt_private_pem, jwt_public_pem) = parse_jwt_key_env(lookup)?;
        let runtime = parse_runtime_env(lookup)?;
        let ttl_secs = parse_lookup(
            lookup,
            "TTL_GC_INTERVAL_SECS",
            DEFAULT_TTL_GC_INTERVAL.as_secs(),
        )?
        .max(10);
        let shutdown_secs = parse_lookup(
            lookup,
            "GRACEFUL_SHUTDOWN_TIMEOUT_SECS",
            DEFAULT_GRACEFUL_SHUTDOWN_TIMEOUT.as_secs(),
        )?
        .clamp(1, 120);

        let cfg = Self {
            http_bind_addr,
            metrics_bind_addr,
            admin_socket_addr: default_admin_addr_from_env(lookup),
            database_url: Redacted::new(database_url),
            db_max_connections: parse_lookup(
                lookup,
                "DB_MAX_CONNECTIONS",
                DEFAULT_DB_MAX_CONNECTIONS,
            )?
            .clamp(2, 100),
            jwt_seed,
            jwt_private_pem,
            jwt_public_pem,
            jwt_issuer: lookup("JWT_ISSUER").unwrap_or_else(|| DEFAULT_JWT_ISSUER.to_owned()),
            jwt_audience: lookup("JWT_AUDIENCE").unwrap_or_else(|| DEFAULT_JWT_AUDIENCE.to_owned()),
            audit_log_salt: parse_salt_env(lookup)?,
            public_base_url: lookup("PUBLIC_BASE_URL")
                .unwrap_or_else(|| format!("http://{http_bind_addr}")),
            s3: parse_s3_env(lookup)?,
            local_media_dir: lookup("LOCAL_MEDIA_DIR")
                .map_or_else(|| PathBuf::from("./data/media"), PathBuf::from),
            trusted_proxies: parse_trusted_proxies_env(lookup)?,
            runtime,
            turn: TurnServerConfig::from_lookup(lookup)?,
            push: PushDispatchConfig::from_lookup(lookup),
            ttl_gc_interval: Duration::from_secs(ttl_secs),
            graceful_shutdown_timeout: Duration::from_secs(shutdown_secs),
            run_migrations: parse_bool_lookup(lookup, "RUN_MIGRATIONS", true),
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
            turn: TurnServerConfig::default(),
            push: PushDispatchConfig::default(),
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

fn default_admin_addr_from_env<F>(lookup: &F) -> String
where
    F: Fn(&str) -> Option<String>,
{
    lookup("ADMIN_SOCKET_PATH")
        .or_else(|| lookup("ADMIN_BIND_ADDR"))
        .unwrap_or_else(default_admin_addr)
}

type JwtKeyTuple = (
    Option<Redacted<[u8; 32]>>,
    Option<Redacted<String>>,
    Option<String>,
);

fn parse_jwt_key_env<F>(lookup: &F) -> Result<JwtKeyTuple, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(seed_hex) = lookup("JWT_ED25519_SEED_HEX") {
        let seed = decode_hex_32(&seed_hex, "JWT_ED25519_SEED_HEX")?;
        return Ok((Some(Redacted::new(seed)), None, None));
    }
    let priv_pem = lookup("JWT_PRIVATE_PEM").map(Redacted::new);
    let pub_pem = lookup("JWT_PUBLIC_PEM");
    if priv_pem.is_some() != pub_pem.is_some() {
        return Err(AppError::InvalidInput {
            message: "JWT_PRIVATE_PEM and JWT_PUBLIC_PEM must both be set".to_owned(),
        });
    }
    Ok((None, priv_pem, pub_pem))
}

fn parse_salt_env<F>(lookup: &F) -> Result<Redacted<[u8; 32]>, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(salt_hex) = lookup("AUDIT_LOG_SALT_HEX") {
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

fn parse_s3_env<F>(lookup: &F) -> Result<Option<S3StorageConfig>, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    let Some(endpoint) = lookup("S3_ENDPOINT") else {
        return Ok(None);
    };
    let access_key_id = required_lookup(lookup, "S3_ACCESS_KEY_ID")?;
    let secret_access_key = required_lookup(lookup, "S3_SECRET_ACCESS_KEY")?;
    Ok(Some(S3StorageConfig {
        endpoint,
        region: lookup("S3_REGION").unwrap_or_else(|| "us-east-1".to_owned()),
        bucket: lookup("S3_BUCKET").unwrap_or_else(|| "chat-media".to_owned()),
        access_key_id: Redacted::new(access_key_id),
        secret_access_key: Redacted::new(secret_access_key),
        path_style: parse_bool_lookup(lookup, "S3_PATH_STYLE", true),
    }))
}

fn parse_trusted_proxies_env<F>(lookup: &F) -> Result<TrustedProxies, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    let Some(raw) = lookup("TRUSTED_PROXIES") else {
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

fn parse_runtime_env<F>(lookup: &F) -> Result<RuntimeConfig, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    let mut rt = RuntimeConfig::default();
    rt.server_ttl_days = parse_lookup(lookup, "SERVER_TTL_DAYS", rt.server_ttl_days)?;
    rt.allow_public_signup =
        parse_bool_lookup(lookup, "ALLOW_PUBLIC_SIGNUP", rt.allow_public_signup);
    rt.is_draining = parse_bool_lookup(lookup, "SERVER_DRAINING", rt.is_draining);
    rt.edit_window_secs = parse_lookup(lookup, "EDIT_WINDOW_SECS", rt.edit_window_secs)?;
    rt.ws_conn_send_cap_bytes =
        parse_lookup(lookup, "WS_CONN_SEND_CAP_BYTES", rt.ws_conn_send_cap_bytes)?;
    rt.ws_global_send_cap_bytes = parse_lookup(
        lookup,
        "WS_GLOBAL_SEND_CAP_BYTES",
        rt.ws_global_send_cap_bytes,
    )?;
    rt.argon2_max_concurrency =
        parse_lookup(lookup, "ARGON2_MAX_CONCURRENCY", rt.argon2_max_concurrency)?;
    rt.ws_msgs_per_10s = parse_lookup(lookup, "WS_MSGS_PER_10S", rt.ws_msgs_per_10s)?;
    rt.max_calls_per_min = parse_lookup(lookup, "MAX_CALLS_PER_MIN", rt.max_calls_per_min)?;
    rt.validate()?;
    Ok(rt)
}

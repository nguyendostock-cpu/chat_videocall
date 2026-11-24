//! Startup configuration model for `chat-gateway` (`WP-09`, `WP-13`, `HRK-G3-P2-02`).

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use ring::rand::{SecureRandom as _, SystemRandom};
use tracing::warn;

use chat_common::config::{
    ClusterConfig, PushDispatchConfig, QuicConfig, RegionMediaConfig, RuntimeConfig, SfuConfig,
    ShardConfig, TelemetryConfig, TurnServerConfig, optional_env,
};
use chat_common::error::AppError;
use chat_common::security::{Ed25519JwtCodec, Redacted};
use chat_common::storage::S3StorageConfig;

use crate::middleware::TrustedProxies;
use crate::modules::calls::{
    CallJoinTokenSigner, DEFAULT_SFU_TOKEN_AUDIENCE, DEFAULT_SFU_TOKEN_ISSUER,
};

use super::config_env::{default_admin_addr, load_gateway_config};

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
    pub sfu: SfuConfig,
    pub cluster: ClusterConfig,
    pub shard: ShardConfig,
    pub region_media: RegionMediaConfig,
    pub quic: QuicConfig,
    pub telemetry: TelemetryConfig,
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
            .field("sfu", &self.sfu)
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
        load_gateway_config(lookup)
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
            sfu: SfuConfig::default(),
            cluster: ClusterConfig::default(),
            shard: ShardConfig::default(),
            region_media: RegionMediaConfig {
                turn_ip_binding_enabled: false,
                ..RegionMediaConfig::default()
            },
            quic: QuicConfig::default(),
            telemetry: TelemetryConfig::default(),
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
        fill_os_random(&mut ephemeral_seed);
        warn!(
            service = "gateway",
            "JWT_ED25519_SEED_HEX and JWT_*_PEM not set; generated ephemeral Ed25519 signing seed"
        );
        Ok(Ed25519JwtCodec::from_seed(
            ephemeral_seed,
            self.jwt_issuer.clone(),
            self.jwt_audience.clone(),
        ))
    }

    /// Constructs the [`CallJoinTokenSigner`] used to sign SFU `CallJoinToken`s (`EdDSA`).
    ///
    /// Uses `SFU_SIGNING_SECRET` when explicitly set; otherwise derives from the
    /// gateway's configured Ed25519 keypair (`JWT_*_PEM` or `JWT_ED25519_SEED_HEX`)
    /// or generates an ephemeral 32-byte seed when no static secret/key is provided.
    pub fn build_sfu_token_signer(&self) -> Result<CallJoinTokenSigner, AppError> {
        if let Some(secret) = self
            .sfu
            .signing_secret
            .as_ref()
            .filter(|s| !s.expose().trim().is_empty())
        {
            return Ok(CallJoinTokenSigner::from_sfu_secret(
                secret,
                DEFAULT_SFU_TOKEN_ISSUER,
                DEFAULT_SFU_TOKEN_AUDIENCE,
            ));
        }
        if let (Some(priv_pem), Some(pub_pem)) =
            (self.jwt_private_pem.as_ref(), self.jwt_public_pem.as_ref())
        {
            return CallJoinTokenSigner::from_pem_pair(
                priv_pem.expose().as_bytes(),
                pub_pem.as_bytes(),
                DEFAULT_SFU_TOKEN_ISSUER,
                DEFAULT_SFU_TOKEN_AUDIENCE,
            );
        }
        if let Some(seed) = self.jwt_seed.as_ref() {
            return Ok(CallJoinTokenSigner::from_seed(
                *seed.expose(),
                DEFAULT_SFU_TOKEN_ISSUER,
                DEFAULT_SFU_TOKEN_AUDIENCE,
            ));
        }
        let mut ephemeral_seed = [0_u8; 32];
        fill_os_random(&mut ephemeral_seed);
        warn!(
            service = "gateway",
            "SFU_SIGNING_SECRET and JWT Ed25519 keys unset; generated ephemeral SFU token seed"
        );
        Ok(CallJoinTokenSigner::from_seed(
            ephemeral_seed,
            DEFAULT_SFU_TOKEN_ISSUER,
            DEFAULT_SFU_TOKEN_AUDIENCE,
        ))
    }
}

pub(super) fn fill_os_random(dst: &mut [u8; 32]) {
    if SystemRandom::new().fill(dst).is_err() {
        dst[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        dst[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;

//! Environment variable parsing and alias resolution for [`GatewayConfig`] (`HRK-G3-P2-02`).

use std::path::PathBuf;
use std::time::Duration;

use chat_common::config::{
    ClusterConfig, PushDispatchConfig, QuicConfig, RegionMediaConfig, RuntimeConfig, SfuConfig,
    ShardConfig, TelemetryConfig, TurnServerConfig, parse_bool_lookup, parse_first_lookup,
    parse_lookup, required_lookup,
};
use chat_common::error::AppError;
use chat_common::security::Redacted;
use chat_common::storage::S3StorageConfig;

#[cfg(unix)]
use crate::admin_socket::DEFAULT_ADMIN_UNIX_SOCKET;
#[cfg(not(unix))]
use crate::admin_socket::DEFAULT_ADMIN_WINDOWS_ADDR;
use crate::middleware::TrustedProxies;
use crate::ws::DEFAULT_GRACEFUL_SHUTDOWN_TIMEOUT;

use super::config::{
    DEFAULT_DB_MAX_CONNECTIONS, DEFAULT_HTTP_BIND_ADDR, DEFAULT_JWT_AUDIENCE, DEFAULT_JWT_ISSUER,
    DEFAULT_METRICS_BIND_ADDR, DEFAULT_TTL_GC_INTERVAL, GatewayConfig, fill_os_random,
};

type JwtKeyTuple = (
    Option<Redacted<[u8; 32]>>,
    Option<Redacted<String>>,
    Option<String>,
);

/// Parses a validated [`GatewayConfig`] from an injectable environment lookup closure.
pub(super) fn load_gateway_config<F>(lookup: &F) -> Result<GatewayConfig, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    let database_url = required_lookup(lookup, "DATABASE_URL")?;
    let http_bind_addr = parse_first_lookup(
        lookup,
        &["HTTP_BIND_ADDR", "GATEWAY_BIND_ADDR", "GATEWAY_LISTEN_ADDR"],
        DEFAULT_HTTP_BIND_ADDR,
    )?;
    let metrics_bind_addr = parse_first_lookup(
        lookup,
        &["METRICS_BIND_ADDR", "METRICS_LISTEN_ADDR"],
        DEFAULT_METRICS_BIND_ADDR,
    )?;
    let (jwt_seed, jwt_private_pem, jwt_public_pem) = parse_jwt_key_env(lookup)?;
    let (ttl_gc_interval, graceful_shutdown_timeout) = parse_durations_env(lookup)?;
    let runtime = parse_runtime_env(lookup)?;

    let cfg = GatewayConfig {
        http_bind_addr,
        metrics_bind_addr,
        admin_socket_addr: default_admin_addr_from_env(lookup),
        database_url: Redacted::new(database_url),
        db_max_connections: parse_lookup(lookup, "DB_MAX_CONNECTIONS", DEFAULT_DB_MAX_CONNECTIONS)?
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
        local_media_dir: first_lookup(lookup, &["LOCAL_MEDIA_DIR", "LOCAL_FS_MEDIA_DIR"])
            .map_or_else(|| PathBuf::from("./data/media"), PathBuf::from),
        trusted_proxies: parse_trusted_proxies_env(lookup)?,
        runtime,
        turn: TurnServerConfig::from_lookup(lookup)?,
        push: PushDispatchConfig::from_lookup(lookup),
        sfu: SfuConfig::from_lookup(lookup)?,
        cluster: ClusterConfig::from_lookup(lookup)?,
        shard: ShardConfig::from_lookup(lookup)?,
        region_media: RegionMediaConfig::from_lookup(lookup)?,
        quic: QuicConfig::from_lookup(lookup)?,
        telemetry: TelemetryConfig::from_lookup(lookup)?,
        ttl_gc_interval,
        graceful_shutdown_timeout,
        run_migrations: parse_bool_lookup(lookup, "RUN_MIGRATIONS", true),
    };
    cfg.runtime.validate()?;
    cfg.sfu.validate()?;
    Ok(cfg)
}

fn parse_durations_env<F>(lookup: &F) -> Result<(Duration, Duration), AppError>
where
    F: Fn(&str) -> Option<String>,
{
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
    Ok((
        Duration::from_secs(ttl_secs),
        Duration::from_secs(shutdown_secs),
    ))
}

pub(super) fn default_admin_addr() -> String {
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
    first_lookup(lookup, &["ADMIN_SOCKET_PATH", "ADMIN_BIND_ADDR"])
        .unwrap_or_else(default_admin_addr)
}

fn parse_jwt_key_env<F>(lookup: &F) -> Result<JwtKeyTuple, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(seed_hex) = lookup("JWT_ED25519_SEED_HEX") {
        let seed = decode_hex_32(&seed_hex, "JWT_ED25519_SEED_HEX")?;
        return Ok((Some(Redacted::new(seed)), None, None));
    }
    let priv_pem = first_lookup(lookup, &["JWT_PRIVATE_PEM", "JWT_ED25519_PRIVATE_KEY_PEM"])
        .map(Redacted::new);
    let pub_pem = first_lookup(lookup, &["JWT_PUBLIC_PEM", "JWT_ED25519_PUBLIC_KEY_PEM"]);
    if priv_pem.is_some() != pub_pem.is_some() {
        return Err(AppError::InvalidInput {
            message: "JWT private and public PEM variables must both be set".to_owned(),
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
    fill_os_random(&mut salt);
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
    let public_endpoint = lookup("S3_PUBLIC_ENDPOINT")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let access_key_id = required_lookup(lookup, "S3_ACCESS_KEY_ID")?;
    let secret_access_key = required_lookup(lookup, "S3_SECRET_ACCESS_KEY")?;
    Ok(Some(S3StorageConfig {
        endpoint,
        public_endpoint,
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
    let Some(raw) = first_lookup(lookup, &["TRUSTED_PROXIES", "TRUSTED_PROXY_CIDRS"]) else {
        return Ok(TrustedProxies::loopback_only());
    };
    TrustedProxies::parse_csv(&raw)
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

fn first_lookup<F>(lookup: &F, names: &[&str]) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    for &name in names {
        if let Some(value) = lookup(name) {
            return Some(value);
        }
    }
    None
}

//! Local administrative server (`/run/chat-server/admin.sock` `chmod 0660` on Unix;
//! loopback TCP on non-Unix) for `chat-admin-cli` (`WP-02`, `US-042`, `api-design.md` §3.2 G).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use rand::Rng as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::sync::watch;
use tracing::{info, warn};
use uuid::Uuid;
use zeroize::Zeroize;

use chat_common::clock::Clock;
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::error::AppError;
use chat_common::security::Redacted;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker, SessionRevokedSignal};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::hub::WsHub;

/// Default Unix domain socket path on Linux/macOS (`api-design.md` §3.2 G).
pub const DEFAULT_ADMIN_UNIX_SOCKET: &str = "/run/chat-server/admin.sock";
/// Default loopback TCP address on non-Unix hosts (Windows dev/test).
pub const DEFAULT_ADMIN_WINDOWS_ADDR: &str = "127.0.0.1:9092";
/// Maximum HTTP request line / body size accepted on the local admin socket (64 KiB).
const MAX_ADMIN_FRAME_BYTES: usize = 64 * 1024;
/// Default one-time admin password-reset token lifetime in minutes.
const ADMIN_RESET_TTL_MINUTES: i64 = 15;

/// Live operational statistics returned by `GET /admin/v1/stats`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminStatsResponse {
    pub active_ws_connections: usize,
    pub global_ws_send_buffer_bytes: usize,
    pub global_ws_send_cap_bytes: usize,
    pub in_flight_ws_commands: usize,
    pub is_draining: bool,
    pub server_ttl_days: u16,
    pub allow_public_signup: bool,
    pub argon2_max_concurrency: usize,
    pub rate_limit_tracked_keys: usize,
    pub uptime_secs: u64,
}

/// Response returned by `POST /admin/v1/users/{user_id}/kick`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminKickResponse {
    pub user_id: Uuid,
    pub revoked_devices: usize,
}

/// Response returned by `POST /admin/v1/devices/{device_id}/revoke`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminRevokeDeviceResponse {
    pub device_id: Uuid,
    pub revoked: bool,
}

/// Response returned by `POST /admin/v1/users/{user_id}/reset-password-token`.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminResetPasswordTokenResponse {
    pub user_id: Uuid,
    pub reset_token: String,
    pub expires_at: DateTime<Utc>,
}

impl fmt::Debug for AdminResetPasswordTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdminResetPasswordTokenResponse")
            .field("user_id", &self.user_id)
            .field("reset_token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Response returned by `POST /admin/v1/config/reload`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminConfigReloadResponse {
    pub reloaded: bool,
    pub server_ttl_days: u16,
    pub allow_public_signup: bool,
    pub is_draining: bool,
}

/// Revoked `(user_id, device_id, session_ver)` tuple produced by admin kick/revoke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdminRevokedDevice {
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub session_ver: u32,
}

/// Hook invoked by `POST /admin/v1/config/reload` (`SIGHUP` equivalent) to load fresh settings.
pub trait ConfigReloadProvider: Send + Sync + fmt::Debug {
    /// Returns the updated [`RuntimeConfig`] to swap into [`RuntimeConfigStore`].
    fn load_updated_config(&self, current: &RuntimeConfig) -> Result<RuntimeConfig, AppError>;
}

/// Default config reload provider re-reading environment overrides (`SERVER_TTL_DAYS`,
/// `ALLOW_PUBLIC_SIGNUP`, `SERVER_DRAINING`, `ARGON2_MAX_CONCURRENCY`).
#[derive(Debug, Default, Clone, Copy)]
pub struct EnvConfigReloadProvider;

impl ConfigReloadProvider for EnvConfigReloadProvider {
    fn load_updated_config(&self, current: &RuntimeConfig) -> Result<RuntimeConfig, AppError> {
        let mut next = current.clone();
        if let Ok(raw_ttl) = std::env::var("SERVER_TTL_DAYS")
            && let Ok(parsed) = raw_ttl.trim().parse::<u16>()
        {
            next.server_ttl_days = parsed;
        }
        if let Ok(raw_signup) = std::env::var("ALLOW_PUBLIC_SIGNUP") {
            match raw_signup.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => next.allow_public_signup = true,
                "false" | "0" | "no" => next.allow_public_signup = false,
                _ => {}
            }
        }
        if let Ok(raw_drain) = std::env::var("SERVER_DRAINING") {
            match raw_drain.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => next.is_draining = true,
                "false" | "0" | "no" => next.is_draining = false,
                _ => {}
            }
        }
        if let Ok(raw_argon) = std::env::var("ARGON2_MAX_CONCURRENCY")
            && let Ok(parsed) = raw_argon.trim().parse::<usize>()
        {
            next.argon2_max_concurrency = parsed;
        }
        next.validate()?;
        Ok(next)
    }
}

/// Persistence abstraction for admin socket operations.
#[async_trait]
pub trait AdminRepository: Send + Sync + fmt::Debug {
    /// Revokes all active devices of `user_id` with `ADMIN_KICK`.
    async fn kick_user(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Vec<AdminRevokedDevice>, AppError>;

    /// Revokes a single active `device_id` with `ADMIN_KICK`.
    async fn revoke_device(
        &self,
        device_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<AdminRevokedDevice>, AppError>;

    /// Inserts an `ADMIN_CLI` one-time password reset token hash for `user_id`.
    async fn issue_reset_password_token(
        &self,
        user_id: Uuid,
        token_hash: &[u8],
        expires_at: DateTime<Utc>,
    ) -> Result<bool, AppError>;
}

/// PostgreSQL-backed [`AdminRepository`].
#[derive(Debug, Clone)]
pub struct PgAdminRepository {
    pool: PgPool,
}

impl PgAdminRepository {
    /// Creates a new `PostgreSQL` admin repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl AdminRepository for PgAdminRepository {
    async fn kick_user(
        &self,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Vec<AdminRevokedDevice>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let rows: Vec<(Uuid, i32)> = sqlx::query_as(
            "UPDATE user_devices
             SET revoked_at = $2,
                 refresh_token_hash = NULL,
                 session_ver = session_ver + 1
             WHERE user_id = $1 AND revoked_at IS NULL
             RETURNING id, session_ver - 1",
        )
        .bind(user_id)
        .bind(now)
        .fetch_all(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let expires_at = now + ChronoDuration::minutes(15);
        for (device_id, sver_i32) in &rows {
            sqlx::query(
                "INSERT INTO revoked_device_events (
                    device_id, user_id, revoked_session_ver, reason, expires_at
                 ) VALUES ($1, $2, $3, 'ADMIN_KICK', $4)",
            )
            .bind(device_id)
            .bind(user_id)
            .bind(sver_i32)
            .bind(expires_at)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        }

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(rows
            .into_iter()
            .map(|(device_id, sver_i32)| AdminRevokedDevice {
                user_id,
                device_id,
                session_ver: u32::try_from(sver_i32).unwrap_or(1),
            })
            .collect())
    }

    async fn revoke_device(
        &self,
        device_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<AdminRevokedDevice>, AppError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        let row: Option<(Uuid, i32)> = sqlx::query_as(
            "UPDATE user_devices
             SET revoked_at = $2,
                 refresh_token_hash = NULL,
                 session_ver = session_ver + 1
             WHERE id = $1 AND revoked_at IS NULL
             RETURNING user_id, session_ver - 1",
        )
        .bind(device_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        let Some((user_id, sver_i32)) = row else {
            return Ok(None);
        };

        sqlx::query(
            "INSERT INTO revoked_device_events (
                device_id, user_id, revoked_session_ver, reason, expires_at
             ) VALUES ($1, $2, $3, 'ADMIN_KICK', $4)",
        )
        .bind(device_id)
        .bind(user_id)
        .bind(sver_i32)
        .bind(now + ChronoDuration::minutes(15))
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(Some(AdminRevokedDevice {
            user_id,
            device_id,
            session_ver: u32::try_from(sver_i32).unwrap_or(1),
        }))
    }

    async fn issue_reset_password_token(
        &self,
        user_id: Uuid,
        token_hash: &[u8],
        expires_at: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        let user_exists: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM users WHERE id = $1 AND status <> 'DELETED'")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;

        if user_exists.is_none() {
            return Ok(false);
        }

        sqlx::query(
            "INSERT INTO password_reset_tokens (id, user_id, token_hash, issued_via, expires_at)
             VALUES ($1, $2, $3, 'ADMIN_CLI', $4)",
        )
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(token_hash)
        .bind(expires_at)
        .execute(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(true)
    }
}

/// Shared dependencies for the local admin control socket.
#[derive(Debug, Clone)]
pub struct AdminSocketState {
    pub repo: Arc<dyn AdminRepository>,
    pub ws_hub: Arc<WsHub>,
    pub jwt: AuthJwtState,
    pub config_store: Arc<RuntimeConfigStore>,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub audit: Arc<AuditLogger>,
    pub reload_provider: Arc<dyn ConfigReloadProvider>,
    pub clock: Arc<dyn Clock>,
    pub started_at_secs: i64,
}

impl AdminSocketState {
    /// Creates production [`AdminSocketState`] backed by `PostgreSQL` and environment config reload.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn from_pg(
        pool: PgPool,
        ws_hub: Arc<WsHub>,
        jwt: AuthJwtState,
        config_store: Arc<RuntimeConfigStore>,
        rate_limiter: Arc<RateLimitState>,
        broker: Arc<dyn MessageBroker>,
        audit: Arc<AuditLogger>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let started_at_secs = clock.now_unix_secs();
        Self {
            repo: Arc::new(PgAdminRepository::new(pool)),
            ws_hub,
            jwt,
            config_store,
            rate_limiter,
            broker,
            audit,
            reload_provider: Arc::new(EnvConfigReloadProvider),
            clock,
            started_at_secs,
        }
    }
}

/// Dispatches one parsed local HTTP/1.1 admin request and returns `(status_code, status_text, json_body)`.
pub async fn dispatch_admin_command(
    method: &str,
    path: &str,
    state: &AdminSocketState,
) -> (u16, &'static str, String) {
    match (method, path) {
        ("GET", "/admin/v1/stats") => handle_stats(state),
        ("POST", "/admin/v1/config/reload") => handle_config_reload(state).await,
        ("POST", p) => {
            if let Some(rest) = p.strip_prefix("/admin/v1/users/") {
                if let Some(uid_str) = rest.strip_suffix("/kick") {
                    return handle_kick_user(uid_str, state).await;
                }
                if let Some(uid_str) = rest.strip_suffix("/reset-password-token") {
                    return handle_reset_password_token(uid_str, state).await;
                }
            }
            if let Some(rest) = p.strip_prefix("/admin/v1/devices/")
                && let Some(did_str) = rest.strip_suffix("/revoke")
            {
                return handle_revoke_device(did_str, state).await;
            }
            json_error(404, "Not Found", "NOT_FOUND", "Unknown admin endpoint")
        }
        _ => json_error(
            405,
            "Method Not Allowed",
            "INVALID_INPUT",
            "Unsupported method",
        ),
    }
}

fn handle_stats(state: &AdminSocketState) -> (u16, &'static str, String) {
    let cfg = state.config_store.load();
    let now_secs = state.clock.now_unix_secs();
    let uptime_secs = u64::try_from(now_secs.saturating_sub(state.started_at_secs)).unwrap_or(0);
    let payload = AdminStatsResponse {
        active_ws_connections: state.ws_hub.active_connections(),
        global_ws_send_buffer_bytes: state.ws_hub.global_buffer().current_bytes(),
        global_ws_send_cap_bytes: state.ws_hub.global_buffer().max_bytes(),
        in_flight_ws_commands: state.ws_hub.in_flight_count(),
        is_draining: state.ws_hub.is_draining() || cfg.is_draining,
        server_ttl_days: cfg.server_ttl_days,
        allow_public_signup: cfg.allow_public_signup,
        argon2_max_concurrency: cfg.argon2_max_concurrency,
        rate_limit_tracked_keys: state.rate_limiter.total_tracked_keys(),
        uptime_secs,
    };
    serialize_ok(&payload)
}

async fn handle_kick_user(
    user_id_str: &str,
    state: &AdminSocketState,
) -> (u16, &'static str, String) {
    let Ok(user_id) = Uuid::parse_str(user_id_str) else {
        return json_error(400, "Bad Request", "INVALID_INPUT", "Invalid user UUID");
    };
    let revoked = match state.repo.kick_user(user_id, state.clock.now_utc()).await {
        Ok(list) => list,
        Err(err) => {
            return json_error(
                500,
                "Internal Server Error",
                err.error_code().as_str(),
                "Database error",
            );
        }
    };

    for item in &revoked {
        state.jwt.mark_revoked(item.device_id, item.session_ver);
        let _ = state
            .broker
            .publish(
                BrokerTopic::SessionRevocations,
                BrokerEvent::SessionRevoked(SessionRevokedSignal {
                    user_id: item.user_id,
                    device_id: item.device_id,
                    revoked_session_ver: item.session_ver,
                    reason: "ADMIN_KICK".to_owned(),
                }),
            )
            .await;
    }

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: None,
            actor_device_id: None,
            actor_ip: None,
            action: AuditAction::AdminKick,
            target_type: Some("users"),
            target_id: Some(user_id),
            metadata: json!({ "revoked_devices": revoked.len() }),
        })
        .await;

    serialize_ok(&AdminKickResponse {
        user_id,
        revoked_devices: revoked.len(),
    })
}

async fn handle_revoke_device(
    device_id_str: &str,
    state: &AdminSocketState,
) -> (u16, &'static str, String) {
    let Ok(device_id) = Uuid::parse_str(device_id_str) else {
        return json_error(400, "Bad Request", "INVALID_INPUT", "Invalid device UUID");
    };
    let outcome = match state
        .repo
        .revoke_device(device_id, state.clock.now_utc())
        .await
    {
        Ok(v) => v,
        Err(err) => {
            return json_error(
                500,
                "Internal Server Error",
                err.error_code().as_str(),
                "Database error",
            );
        }
    };

    let Some(revoked) = outcome else {
        return json_error(404, "Not Found", "NOT_FOUND", "Active device not found");
    };

    state
        .jwt
        .mark_revoked(revoked.device_id, revoked.session_ver);
    let _ = state
        .broker
        .publish(
            BrokerTopic::SessionRevocations,
            BrokerEvent::SessionRevoked(SessionRevokedSignal {
                user_id: revoked.user_id,
                device_id: revoked.device_id,
                revoked_session_ver: revoked.session_ver,
                reason: "ADMIN_KICK".to_owned(),
            }),
        )
        .await;

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: None,
            actor_device_id: None,
            actor_ip: None,
            action: AuditAction::AdminRevokeDevice,
            target_type: Some("user_devices"),
            target_id: Some(device_id),
            metadata: json!({ "revoked_session_ver": revoked.session_ver }),
        })
        .await;

    serialize_ok(&AdminRevokeDeviceResponse {
        device_id,
        revoked: true,
    })
}

async fn handle_reset_password_token(
    user_id_str: &str,
    state: &AdminSocketState,
) -> (u16, &'static str, String) {
    let Ok(user_id) = Uuid::parse_str(user_id_str) else {
        return json_error(400, "Bad Request", "INVALID_INPUT", "Invalid user UUID");
    };

    let mut raw_bytes = [0_u8; 32];
    rand::rng().fill_bytes(&mut raw_bytes);
    let raw_token = Redacted::new(URL_SAFE_NO_PAD.encode(raw_bytes));
    raw_bytes.zeroize();
    let token_hash = Sha256::digest(raw_token.expose().as_bytes()).to_vec();
    let expires_at = state.clock.now_utc() + ChronoDuration::minutes(ADMIN_RESET_TTL_MINUTES);

    match state
        .repo
        .issue_reset_password_token(user_id, &token_hash, expires_at)
        .await
    {
        Ok(true) => {}
        Ok(false) => return json_error(404, "Not Found", "NOT_FOUND", "User not found"),
        Err(err) => {
            return json_error(
                500,
                "Internal Server Error",
                err.error_code().as_str(),
                "Database error",
            );
        }
    }

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: None,
            actor_device_id: None,
            actor_ip: None,
            action: AuditAction::AdminResetPasswordToken,
            target_type: Some("users"),
            target_id: Some(user_id),
            metadata: json!({ "issued_via": "ADMIN_CLI" }),
        })
        .await;

    serialize_ok(&AdminResetPasswordTokenResponse {
        user_id,
        reset_token: raw_token.expose().clone(),
        expires_at,
    })
}

async fn handle_config_reload(state: &AdminSocketState) -> (u16, &'static str, String) {
    let current = state.config_store.load();
    let next = match state.reload_provider.load_updated_config(&current) {
        Ok(cfg) => cfg,
        Err(err) => {
            return json_error(
                400,
                "Bad Request",
                err.error_code().as_str(),
                &err.client_message(),
            );
        }
    };

    if let Err(err) = state.config_store.reload(next.clone()) {
        return json_error(
            400,
            "Bad Request",
            err.error_code().as_str(),
            &err.client_message(),
        );
    }

    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: None,
            actor_device_id: None,
            actor_ip: None,
            action: AuditAction::AdminConfigReloaded,
            target_type: Some("system_metadata"),
            target_id: None,
            metadata: json!({
                "server_ttl_days": next.server_ttl_days,
                "allow_public_signup": next.allow_public_signup,
                "is_draining": next.is_draining,
            }),
        })
        .await;

    serialize_ok(&AdminConfigReloadResponse {
        reloaded: true,
        server_ttl_days: next.server_ttl_days,
        allow_public_signup: next.allow_public_signup,
        is_draining: next.is_draining,
    })
}

fn serialize_ok<T: Serialize>(value: &T) -> (u16, &'static str, String) {
    match serde_json::to_string(value) {
        Ok(json) => (200, "OK", json),
        Err(_) => json_error(
            500,
            "Internal Server Error",
            "INTERNAL",
            "Serialization error",
        ),
    }
}

fn json_error(
    status: u16,
    reason: &'static str,
    error_code: &str,
    message: &str,
) -> (u16, &'static str, String) {
    let body = json!({
        "error_code": error_code,
        "message": message,
    })
    .to_string();
    (status, reason, body)
}

/// Handles a single local admin stream (`UnixStream` on Unix, loopback `TcpStream` on Windows,
/// or `tokio::io::DuplexStream` in tests) speaking minimal HTTP/1.1 JSON.
pub async fn handle_admin_stream<S>(stream: S, state: Arc<AdminSocketState>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (reader_half, mut writer_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader_half);

    let mut request_line = String::new();
    let read_res =
        tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut request_line)).await;
    if !matches!(read_res, Ok(Ok(n)) if n > 0 && n <= MAX_ADMIN_FRAME_BYTES) {
        return;
    }

    // Drain HTTP headers until empty CRLF line (bounded to prevent slowloris).
    let mut header_count = 0_usize;
    loop {
        let mut hdr = String::new();
        let res = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut hdr)).await;
        match res {
            Ok(Ok(0) | Err(_)) | Err(_) => break,
            Ok(Ok(_)) => {
                if hdr == "\r\n" || hdr == "\n" {
                    break;
                }
                header_count = header_count.saturating_add(1);
                if header_count > 64 || hdr.len() > 8 * 1024 {
                    let (code, text, body) =
                        json_error(400, "Bad Request", "INVALID_INPUT", "Header limit exceeded");
                    let _ = write_http_response(&mut writer_half, code, text, &body).await;
                    return;
                }
            }
        }
    }

    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
        let (code, text, body) = json_error(
            400,
            "Bad Request",
            "INVALID_INPUT",
            "Malformed request line",
        );
        let _ = write_http_response(&mut writer_half, code, text, &body).await;
        return;
    };

    let (code, text, body) = dispatch_admin_command(method, path, &state).await;
    let _ = write_http_response(&mut writer_half, code, text, &body).await;
}

async fn write_http_response<W: AsyncWrite + Unpin>(
    writer: &mut W,
    status: u16,
    reason: &str,
    body: &str,
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(body.as_bytes()).await?;
    writer.flush().await
}

/// Starts the Unix Domain Socket listener (`/run/chat-server/admin.sock`, `chmod 0660`) on Unix.
#[cfg(unix)]
pub async fn serve_admin_socket(
    socket_path: &str,
    state: Arc<AdminSocketState>,
    mut drain_rx: watch::Receiver<bool>,
) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;

    let path = Path::new(socket_path);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }
    if path.exists() {
        let _ = tokio::fs::remove_file(path).await;
    }

    let listener =
        tokio::net::UnixListener::bind(path).map_err(|err| AppError::Storage(Box::new(err)))?;

    let perms = std::fs::Permissions::from_mode(0o660);
    std::fs::set_permissions(path, perms).map_err(|err| AppError::Storage(Box::new(err)))?;

    info!(
        service = "gateway",
        socket_path, "listening on local admin Unix socket (mode 0660)"
    );

    loop {
        tokio::select! {
            biased;
            changed = drain_rx.changed() => {
                if changed.is_err() || *drain_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _addr)) => {
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            handle_admin_stream(stream, st).await;
                        });
                    }
                    Err(err) => {
                        warn!(service = "gateway", error = %err, "admin Unix socket accept error");
                    }
                }
            }
        }
    }

    let _ = tokio::fs::remove_file(path).await;
    Ok(())
}

/// Starts a loopback-only TCP admin listener on non-Unix platforms (e.g. Windows dev/test).
#[cfg(not(unix))]
pub async fn serve_admin_socket(
    bind_addr: &str,
    state: Arc<AdminSocketState>,
    mut drain_rx: watch::Receiver<bool>,
) -> Result<(), AppError> {
    let addr: std::net::SocketAddr = bind_addr.parse().map_err(|_| AppError::InvalidInput {
        message: "non-Unix admin socket address must be a valid loopback SocketAddr".to_owned(),
    })?;
    if !addr.ip().is_loopback() {
        return Err(AppError::Forbidden);
    }

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    info!(
        service = "gateway",
        bind_addr = %addr,
        "listening on local loopback admin socket"
    );

    loop {
        tokio::select! {
            biased;
            changed = drain_rx.changed() => {
                if changed.is_err() || *drain_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _peer)) => {
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            handle_admin_stream(stream, st).await;
                        });
                    }
                    Err(err) => {
                        warn!(service = "gateway", error = %err, "admin loopback socket accept error");
                    }
                }
            }
        }
    }
    Ok(())
}

/// Spawns a `SIGHUP` handler on Unix that reloads `RuntimeConfigStore` atomically (`US-042`, `ADR-008`).
#[cfg(unix)]
#[must_use]
pub fn spawn_sighup_reloader(
    state: Arc<AdminSocketState>,
    mut drain_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())
        else {
            warn!(service = "gateway", "failed to register SIGHUP handler");
            return;
        };

        loop {
            tokio::select! {
                biased;
                changed = drain_rx.changed() => {
                    if changed.is_err() || *drain_rx.borrow() {
                        break;
                    }
                }
                _ = sig.recv() => {
                    let (status, _, _) = handle_config_reload(&state).await;
                    info!(service = "gateway", status, "processed SIGHUP runtime config reload");
                }
            }
        }
    })
}

/// No-op `SIGHUP` placeholder on non-Unix platforms (use `admin-cli config-reload` over loopback).
#[cfg(not(unix))]
#[must_use]
pub fn spawn_sighup_reloader(
    _state: Arc<AdminSocketState>,
    mut drain_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let _ = drain_rx.changed().await;
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use chrono::{DateTime, TimeZone, Utc};
    use serde_json::Value;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use uuid::Uuid;

    use chat_common::clock::FixedClock;
    use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
    use chat_common::error::AppError;
    use chat_common::security::Ed25519JwtCodec;
    use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker};

    use super::{
        AdminRepository, AdminRevokedDevice, AdminSocketState, ConfigReloadProvider,
        handle_admin_stream,
    };
    use crate::audit::{AuditLogger, InMemoryAuditSink};
    use crate::middleware::auth_jwt::AuthJwtState;
    use crate::middleware::rate_limit::RateLimitState;
    use crate::ws::hub::WsHub;
    use crate::ws::session::MokaSessionRevocationCache;

    #[derive(Debug, Default)]
    struct MockAdminRepo {
        active_devices: Mutex<HashMap<Uuid, (Uuid, u32)>>,
        reset_tokens: Mutex<Vec<(Uuid, Vec<u8>)>>,
    }

    #[async_trait]
    impl AdminRepository for MockAdminRepo {
        async fn kick_user(
            &self,
            user_id: Uuid,
            _now: DateTime<Utc>,
        ) -> Result<Vec<AdminRevokedDevice>, AppError> {
            let mut guard = self.active_devices.lock().unwrap();
            let mut out = Vec::new();
            let keys: Vec<Uuid> = guard
                .iter()
                .filter(|(_, (uid, _))| *uid == user_id)
                .map(|(did, _)| *did)
                .collect();
            for did in keys {
                if let Some((uid, sver)) = guard.remove(&did) {
                    out.push(AdminRevokedDevice {
                        user_id: uid,
                        device_id: did,
                        session_ver: sver,
                    });
                }
            }
            Ok(out)
        }

        async fn revoke_device(
            &self,
            device_id: Uuid,
            _now: DateTime<Utc>,
        ) -> Result<Option<AdminRevokedDevice>, AppError> {
            let mut guard = self.active_devices.lock().unwrap();
            Ok(guard
                .remove(&device_id)
                .map(|(user_id, session_ver)| AdminRevokedDevice {
                    user_id,
                    device_id,
                    session_ver,
                }))
        }

        async fn issue_reset_password_token(
            &self,
            user_id: Uuid,
            token_hash: &[u8],
            _expires_at: DateTime<Utc>,
        ) -> Result<bool, AppError> {
            self.reset_tokens
                .lock()
                .unwrap()
                .push((user_id, token_hash.to_vec()));
            Ok(true)
        }
    }

    #[derive(Debug)]
    struct StaticReloadProvider(RuntimeConfig);

    impl ConfigReloadProvider for StaticReloadProvider {
        fn load_updated_config(&self, _current: &RuntimeConfig) -> Result<RuntimeConfig, AppError> {
            Ok(self.0.clone())
        }
    }

    async fn send_raw_admin_http(state: Arc<AdminSocketState>, raw_req: &str) -> (u16, Value) {
        let (mut client, server) = tokio::io::duplex(16 * 1024);
        let task = tokio::spawn(async move {
            handle_admin_stream(server, state).await;
        });

        client.write_all(raw_req.as_bytes()).await.unwrap();
        client.shutdown().await.unwrap();

        let mut resp_bytes = Vec::new();
        client.read_to_end(&mut resp_bytes).await.unwrap();
        task.await.unwrap();

        let resp_str = String::from_utf8(resp_bytes).unwrap();
        let (head, body) = resp_str.split_once("\r\n\r\n").unwrap();
        let status_code: u16 = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let json: Value = serde_json::from_str(body).unwrap();
        (status_code, json)
    }

    #[tokio::test]
    async fn admin_socket_executes_all_5_commands_cross_platform() {
        // Arrange
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let clock = Arc::new(FixedClock::new(start));
        let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
        let ws_hub = Arc::new(WsHub::new(
            Some(Arc::clone(&config_store)),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        ));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [44_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let jwt = AuthJwtState::new(
            codec,
            Arc::new(MokaSessionRevocationCache::default()),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        );
        let broker = Arc::new(InProcessBroker::default());
        let mut sub = broker
            .subscribe(BrokerTopic::SessionRevocations)
            .await
            .unwrap();
        let audit_sink = Arc::new(InMemoryAuditSink::default());
        let audit = Arc::new(AuditLogger::new(
            Arc::clone(&audit_sink) as Arc<_>,
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
            [7_u8; 32],
        ));

        let user_id = Uuid::now_v7();
        let dev_1 = Uuid::now_v7();
        let dev_2 = Uuid::now_v7();
        let repo = Arc::new(MockAdminRepo::default());
        {
            let mut guard = repo.active_devices.lock().unwrap();
            guard.insert(dev_1, (user_id, 1));
            guard.insert(dev_2, (user_id, 2));
        }

        let updated_cfg = RuntimeConfig {
            server_ttl_days: 21,
            allow_public_signup: true,
            ..RuntimeConfig::default()
        };

        let state = Arc::new(AdminSocketState {
            repo: Arc::clone(&repo) as Arc<dyn AdminRepository>,
            ws_hub,
            jwt: jwt.clone(),
            config_store: Arc::clone(&config_store),
            rate_limiter: Arc::new(RateLimitState::new()),
            broker: Arc::clone(&broker) as Arc<dyn MessageBroker>,
            audit,
            reload_provider: Arc::new(StaticReloadProvider(updated_cfg)),
            clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
            started_at_secs: start.timestamp() - 10,
        });

        // Act 1: stats
        let (st_code, st_json) = send_raw_admin_http(
            Arc::clone(&state),
            "GET /admin/v1/stats HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await;
        assert_eq!(st_code, 200);
        assert_eq!(st_json["server_ttl_days"], 14);

        // Act 2: revoke single device
        let (revoke_status, revoke_body) = send_raw_admin_http(
            Arc::clone(&state),
            &format!("POST /admin/v1/devices/{dev_1}/revoke HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        )
        .await;
        assert_eq!(revoke_status, 200);
        assert_eq!(revoke_body["revoked"], true);
        assert!(jwt.is_revoked(dev_1, 1));
        assert!(matches!(
            sub.recv().await.unwrap().event,
            BrokerEvent::SessionRevoked(sig) if sig.device_id == dev_1
        ));

        // Act 3: kick remaining user devices
        let (kick_code, kick_json) = send_raw_admin_http(
            Arc::clone(&state),
            &format!("POST /admin/v1/users/{user_id}/kick HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        )
        .await;
        assert_eq!(kick_code, 200);
        assert_eq!(kick_json["revoked_devices"], 1);
        assert!(jwt.is_revoked(dev_2, 2));

        // Act 4: reset-password-token
        let (rst_code, rst_json) = send_raw_admin_http(
            Arc::clone(&state),
            &format!(
                "POST /admin/v1/users/{user_id}/reset-password-token HTTP/1.1\r\nHost: localhost\r\n\r\n"
            ),
        )
        .await;
        assert_eq!(rst_code, 200);
        assert!(!rst_json["reset_token"].as_str().unwrap().is_empty());
        assert_eq!(repo.reset_tokens.lock().unwrap().len(), 1);

        // Act 5: config/reload
        let (reload_status, reload_body) = send_raw_admin_http(
            Arc::clone(&state),
            "POST /admin/v1/config/reload HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await;
        assert_eq!(reload_status, 200);
        assert_eq!(reload_body["server_ttl_days"], 21);
        assert!(config_store.load().allow_public_signup);
        assert_eq!(audit_sink.snapshot().len(), 4);
    }
}

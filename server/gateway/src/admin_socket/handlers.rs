//! Imperative shell command handlers for the local admin control socket (`US-042`).

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Duration as ChronoDuration;
use ring::rand::{SecureRandom as _, SystemRandom};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use uuid::Uuid;
use zeroize::Zeroize;

use chat_common::clock::Clock;
use chat_common::config::RuntimeConfigStore;
use chat_common::security::Redacted;
use chat_sfu_node::SfuMediaBackend;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker, SessionRevokedSignal};

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::hub::WsHub;

use super::cluster_status::{AdminClusterRuntime, render_cluster_status};
use super::domain::{compute_uptime_secs, json_error, parse_admin_command, serialize_ok};
use super::repo::{AdminRepository, PgAdminRepository};
use super::types::{
    ADMIN_RESET_TTL_MINUTES, AdminCommand, AdminConfigReloadResponse, AdminKickResponse,
    AdminResetPasswordTokenResponse, AdminRevokeDeviceResponse, AdminRevokedDevice,
    AdminStatsResponse, ConfigReloadProvider, EnvConfigReloadProvider,
};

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
    pub sfu_enabled: bool,
    pub sfu_backend: Option<Arc<dyn SfuMediaBackend>>,
    pub cluster_runtime: Option<Arc<AdminClusterRuntime>>,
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
            reload_provider: Arc::new(EnvConfigReloadProvider::new()),
            clock,
            started_at_secs,
            sfu_enabled: false,
            sfu_backend: None,
            cluster_runtime: None,
        }
    }

    /// Attaches SFU runtime stats reporting for `GET /admin/v1/stats` (`WP-28a`).
    #[must_use]
    pub fn with_sfu(
        mut self,
        sfu_enabled: bool,
        sfu_backend: Option<Arc<dyn SfuMediaBackend>>,
    ) -> Self {
        self.sfu_enabled = sfu_enabled;
        self.sfu_backend = sfu_backend;
        self
    }

    /// Attaches Phase 4 cluster/shard/singleflight/QUIC runtime reporting (`WP-37`).
    #[must_use]
    pub fn with_cluster_runtime(mut self, runtime: Arc<AdminClusterRuntime>) -> Self {
        self.cluster_runtime = Some(runtime);
        self
    }
}

/// Dispatches one parsed local HTTP/1.1 admin request and returns `(status_code, status_text, json_body)`.
pub async fn dispatch_admin_command(
    method: &str,
    path: &str,
    state: &AdminSocketState,
) -> (u16, &'static str, String) {
    let command = match parse_admin_command(method, path) {
        Ok(cmd) => cmd,
        Err((status, reason, code, msg)) => return json_error(status, reason, code, msg),
    };
    match command {
        AdminCommand::Stats => handle_stats(state).await,
        AdminCommand::ClusterStatus => render_cluster_status(
            state.cluster_runtime.as_deref(),
            state.clock.now_unix_millis(),
        ),
        AdminCommand::ConfigReload => handle_config_reload(state).await,
        AdminCommand::KickUser(user_id) => handle_kick_user(user_id, state).await,
        AdminCommand::ResetPasswordToken(user_id) => {
            handle_reset_password_token(user_id, state).await
        }
        AdminCommand::RevokeDevice(device_id) => handle_revoke_device(device_id, state).await,
    }
}

async fn handle_stats(state: &AdminSocketState) -> (u16, &'static str, String) {
    let cfg = state.config_store.load();
    let uptime_secs = compute_uptime_secs(state.clock.now_unix_secs(), state.started_at_secs);
    let (sfu_active_rooms, sfu_active_participants, sfu_active_workers) =
        collect_sfu_stats(state.sfu_enabled, state.sfu_backend.as_deref()).await;
    let (singleflight_coalesced_requests, quic_active_connections) = state
        .cluster_runtime
        .as_deref()
        .map_or((0, 0), AdminClusterRuntime::quick_stats);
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
        sfu_enabled: state.sfu_enabled,
        sfu_active_rooms,
        sfu_active_participants,
        sfu_active_workers,
        singleflight_coalesced_requests,
        quic_active_connections,
    };
    serialize_ok(&payload)
}

async fn collect_sfu_stats(
    sfu_enabled: bool,
    backend: Option<&dyn SfuMediaBackend>,
) -> (usize, usize, usize) {
    if !sfu_enabled {
        return (0, 0, 0);
    }
    let Some(sfu) = backend else {
        return (0, 0, 0);
    };
    match sfu.health_check().await {
        Ok(status) => (
            status.active_rooms,
            status.active_participants,
            status.active_workers,
        ),
        Err(_) => (0, 0, 0),
    }
}

async fn handle_kick_user(user_id: Uuid, state: &AdminSocketState) -> (u16, &'static str, String) {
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
        broadcast_admin_revocation(state, *item).await;
    }
    log_admin_audit(
        state,
        AuditAction::AdminKick,
        Some("users"),
        Some(user_id),
        json!({ "revoked_devices": revoked.len() }),
    )
    .await;

    serialize_ok(&AdminKickResponse {
        user_id,
        revoked_devices: revoked.len(),
    })
}

async fn handle_revoke_device(
    device_id: Uuid,
    state: &AdminSocketState,
) -> (u16, &'static str, String) {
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

    broadcast_admin_revocation(state, revoked).await;
    log_admin_audit(
        state,
        AuditAction::AdminRevokeDevice,
        Some("user_devices"),
        Some(device_id),
        json!({ "revoked_session_ver": revoked.session_ver }),
    )
    .await;

    serialize_ok(&AdminRevokeDeviceResponse {
        device_id,
        revoked: true,
    })
}

async fn handle_reset_password_token(
    user_id: Uuid,
    state: &AdminSocketState,
) -> (u16, &'static str, String) {
    let mut raw_bytes = [0_u8; 32];
    if SystemRandom::new().fill(&mut raw_bytes).is_err() {
        raw_bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        raw_bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    }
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

    log_admin_audit(
        state,
        AuditAction::AdminResetPasswordToken,
        Some("users"),
        Some(user_id),
        json!({ "issued_via": "ADMIN_CLI" }),
    )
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

    log_admin_audit(
        state,
        AuditAction::AdminConfigReloaded,
        Some("system_metadata"),
        None,
        json!({
            "server_ttl_days": next.server_ttl_days,
            "allow_public_signup": next.allow_public_signup,
            "is_draining": next.is_draining,
        }),
    )
    .await;

    serialize_ok(&AdminConfigReloadResponse {
        reloaded: true,
        server_ttl_days: next.server_ttl_days,
        allow_public_signup: next.allow_public_signup,
        is_draining: next.is_draining,
    })
}

async fn broadcast_admin_revocation(state: &AdminSocketState, item: AdminRevokedDevice) {
    state.jwt.mark_revoked(item.device_id, item.session_ver);
    if let Err(err) = state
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
        .await
    {
        tracing::warn!(
            service = "gateway",
            device_id = %item.device_id,
            error_code = err.error_code().as_str(),
            "failed to publish admin session revocation event"
        );
    }
}

async fn log_admin_audit(
    state: &AdminSocketState,
    action: AuditAction,
    target_type: Option<&'static str>,
    target_id: Option<Uuid>,
    metadata: serde_json::Value,
) {
    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: None,
            actor_device_id: None,
            actor_ip: None,
            action,
            target_type,
            target_id,
            metadata,
        })
        .await;
}

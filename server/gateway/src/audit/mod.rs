//! Immutable security audit log writer (`audit_logs`) & Zero-PII helpers (`US-036`, `WP-02`).

mod repo;

use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use tracing::{error, info, warn};
use uuid::Uuid;

use chat_common::clock::{Clock, SystemClock};

pub use repo::{AuditSink, InMemoryAuditSink, NoopAuditSink, PgAuditSink};

/// Keys whose values MUST NEVER appear in structured logs or audit metadata (`US-036`).
const SENSITIVE_KEYS: &[&str] = &[
    "password",
    "current_password",
    "new_password",
    "password_hash",
    "access_token",
    "refresh_token",
    "reset_token",
    "call_join_token",
    "token",
    "secret",
    "email",
    "phone",
    "body_text",
    "sdp",
    "sdp_offer",
    "sdp_answer",
    "authorization",
    "cookie",
    "push_token",
    "voip_push_token",
    "turn_credential",
    "sqlcipher_key",
    "encrypted_sender_key_b64",
    "e2ee_ciphertext",
    "signed_prekey_priv",
    "identity_key_priv",
];

/// Canonical security & compliance actions persisted in `audit_logs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AuditAction {
    UserRegistered,
    UserLoggedIn,
    UserLoginFailed,
    UserLoggedOut,
    TokenRefreshed,
    TokenReuseDetected,
    PasswordChanged,
    PasswordResetRequested,
    PasswordResetCompleted,
    DeviceRevoked,
    AdminKick,
    AdminRevokeDevice,
    AdminResetPasswordToken,
    AdminConfigReloaded,
    InviteCreated,
    InviteRedeemed,
    UserBlocked,
    UserUnblocked,
    AbuseReported,
    AccountDeleted,
    E2eeIdentityKeyChanged,
}

impl AuditAction {
    /// Stable uppercase identifier stored in `audit_logs.action`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UserRegistered => "USER_REGISTERED",
            Self::UserLoggedIn => "USER_LOGGED_IN",
            Self::UserLoginFailed => "USER_LOGIN_FAILED",
            Self::UserLoggedOut => "USER_LOGGED_OUT",
            Self::TokenRefreshed => "TOKEN_REFRESHED",
            Self::TokenReuseDetected => "TOKEN_REUSE_DETECTED",
            Self::PasswordChanged => "PASSWORD_CHANGED",
            Self::PasswordResetRequested => "PASSWORD_RESET_REQUESTED",
            Self::PasswordResetCompleted => "PASSWORD_RESET_COMPLETED",
            Self::DeviceRevoked => "DEVICE_REVOKED",
            Self::AdminKick => "ADMIN_KICK",
            Self::AdminRevokeDevice => "ADMIN_REVOKE_DEVICE",
            Self::AdminResetPasswordToken => "ADMIN_RESET_PASSWORD_TOKEN",
            Self::AdminConfigReloaded => "ADMIN_CONFIG_RELOADED",
            Self::InviteCreated => "INVITE_CREATED",
            Self::InviteRedeemed => "INVITE_REDEEMED",
            Self::UserBlocked => "USER_BLOCKED",
            Self::UserUnblocked => "USER_UNBLOCKED",
            Self::AbuseReported => "ABUSE_REPORTED",
            Self::AccountDeleted => "ACCOUNT_DELETED",
            Self::E2eeIdentityKeyChanged => "E2EE_IDENTITY_KEY_CHANGED",
        }
    }
}

/// Structured audit record written to the monthly-partitioned `audit_logs` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub actor_user_id: Option<Uuid>,
    pub actor_device_id: Option<Uuid>,
    pub actor_ip: Option<IpAddr>,
    pub action: AuditAction,
    pub target_type: Option<String>,
    pub target_id: Option<Uuid>,
    pub metadata: Value,
    pub created_at: DateTime<Utc>,
}

/// Input payload for [`AuditLogger::log_event`].
#[derive(Debug, Clone)]
pub struct AuditEventInput {
    pub actor_user_id: Option<Uuid>,
    pub actor_device_id: Option<Uuid>,
    pub actor_ip: Option<IpAddr>,
    pub action: AuditAction,
    pub target_type: Option<&'static str>,
    pub target_id: Option<Uuid>,
    pub metadata: Value,
}

/// High-level Zero-PII audit logger combining database persistence and structured `tracing`.
#[derive(Clone)]
pub struct AuditLogger {
    sink: Arc<dyn AuditSink>,
    clock: Arc<dyn Clock>,
    log_salt: [u8; 32],
}

impl fmt::Debug for AuditLogger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuditLogger")
            .field("sink", &self.sink)
            .field("log_salt", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl AuditLogger {
    /// Creates an [`AuditLogger`] backed by `PgPool` and `SystemClock`.
    #[must_use]
    pub fn from_pg(pool: PgPool, log_salt: [u8; 32]) -> Self {
        Self::new(
            Arc::new(PgAuditSink::new(pool)),
            Arc::new(SystemClock),
            log_salt,
        )
    }

    /// Creates an [`AuditLogger`] with injectable sink and clock.
    #[must_use]
    pub fn new(sink: Arc<dyn AuditSink>, clock: Arc<dyn Clock>, log_salt: [u8; 32]) -> Self {
        Self {
            sink,
            clock,
            log_salt,
        }
    }

    /// Computes a Zero-PII salted hash of `user_id` for structured log correlation.
    #[must_use]
    pub fn user_id_hash(&self, user_id: Uuid) -> String {
        hash_user_id_for_log(user_id, &self.log_salt)
    }

    /// Records a security event to `audit_logs` and emits a Zero-PII structured log entry.
    pub async fn log_event(&self, input: AuditEventInput) {
        let user_hash = input.actor_user_id.map(|uid| self.user_id_hash(uid));
        emit_audit_tracing_log(&input, user_hash.as_deref());

        let event = AuditEvent {
            actor_user_id: input.actor_user_id,
            actor_device_id: input.actor_device_id,
            actor_ip: input.actor_ip,
            action: input.action,
            target_type: input.target_type.map(str::to_owned),
            target_id: input.target_id,
            metadata: sanitize_metadata(input.metadata),
            created_at: self.clock.now_utc(),
        };
        self.persist_audit_event(event).await;
    }

    async fn persist_audit_event(&self, event: AuditEvent) {
        let action = event.action;
        if let Err(err) = self.sink.record(event).await {
            error!(
                service = "gateway",
                action = action.as_str(),
                error_code = err.error_code().as_str(),
                "failed to persist audit_logs record"
            );
        }
    }

    /// Emits a structured Zero-PII warning when an error occurs (never logs secrets).
    pub fn log_auth_failure(&self, request_id: &str, action: AuditAction, error_code: &str) {
        warn!(
            service = "gateway",
            request_id,
            action = action.as_str(),
            error_code,
            "authentication security event"
        );
    }
}

/// Recursively strips sensitive PII, tokens, passwords, and message bodies from JSON metadata.
#[must_use]
pub fn sanitize_metadata(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut clean = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_sensitive_key(&k) {
                    clean.insert(k, Value::String("[REDACTED]".to_owned()));
                } else {
                    clean.insert(k, sanitize_metadata(v));
                }
            }
            Value::Object(clean)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sanitize_metadata).collect()),
        other => other,
    }
}

/// Computes a salted one-way anonymized `user_id_hash` for Zero-PII structured logs.
#[must_use]
pub fn hash_user_id_for_log(user_id: Uuid, salt: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(salt);
    hasher.update(user_id.as_bytes());
    let digest = hasher.finalize();
    hex::encode(digest)
}

fn emit_audit_tracing_log(input: &AuditEventInput, user_hash: Option<&str>) {
    info!(
        service = "gateway",
        action = input.action.as_str(),
        user_id_hash = user_hash.unwrap_or("anonymous"),
        device_id = ?input.actor_device_id,
        target_type = input.target_type.unwrap_or("none"),
        "security audit event"
    );
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEYS
        .iter()
        .any(|needle| lower == *needle || lower.contains(needle))
}

#[cfg(test)]
mod tests;

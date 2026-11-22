//! Immutable security audit log writer (`audit_logs`) & Zero-PII helpers (`US-036`, `WP-02`).

use std::collections::VecDeque;
use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use tracing::{error, info, warn};
use uuid::Uuid;

use chat_common::clock::{Clock, SystemClock};
use chat_common::error::AppError;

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
];

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEYS
        .iter()
        .any(|needle| lower == *needle || lower.contains(needle))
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

/// Sink abstraction for persisting immutable audit logs (`PgPool` in production, in-memory in tests).
#[async_trait]
pub trait AuditSink: Send + Sync + fmt::Debug {
    /// Persists a single sanitized [`AuditEvent`].
    async fn record(&self, event: AuditEvent) -> Result<(), AppError>;
}

/// PostgreSQL-backed sink writing into monthly-partitioned `audit_logs`.
#[derive(Debug, Clone)]
pub struct PgAuditSink {
    pool: PgPool,
}

impl PgAuditSink {
    /// Creates a new `PostgreSQL` audit sink.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl AuditSink for PgAuditSink {
    async fn record(&self, event: AuditEvent) -> Result<(), AppError> {
        let ip_str = event.actor_ip.map(|ip| ip.to_string());
        let meta_json = serde_json::to_string(&sanitize_metadata(event.metadata))
            .map_err(|err| AppError::Internal(Box::new(err)))?;

        sqlx::query(
            "INSERT INTO audit_logs (
                actor_user_id,
                actor_device_id,
                actor_ip,
                action,
                target_type,
                target_id,
                metadata,
                created_at
            ) VALUES ($1, $2, NULLIF($3, '')::INET, $4, $5, $6, $7::JSONB, $8)",
        )
        .bind(event.actor_user_id)
        .bind(event.actor_device_id)
        .bind(ip_str)
        .bind(event.action.as_str())
        .bind(event.target_type)
        .bind(event.target_id)
        .bind(meta_json)
        .bind(event.created_at)
        .execute(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(())
    }
}

/// Bounded in-memory audit sink for deterministic unit tests (never unbounded in RAM).
#[derive(Debug)]
pub struct InMemoryAuditSink {
    max_entries: usize,
    events: Mutex<VecDeque<AuditEvent>>,
}

impl Default for InMemoryAuditSink {
    fn default() -> Self {
        Self::new(1_024)
    }
}

impl InMemoryAuditSink {
    /// Creates a bounded in-memory audit log sink.
    #[must_use]
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            events: Mutex::new(VecDeque::new()),
        }
    }

    /// Returns a snapshot of recorded audit events.
    #[must_use]
    pub fn snapshot(&self) -> Vec<AuditEvent> {
        let guard = match self.events.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.iter().cloned().collect()
    }
}

#[async_trait]
impl AuditSink for InMemoryAuditSink {
    async fn record(&self, mut event: AuditEvent) -> Result<(), AppError> {
        event.metadata = sanitize_metadata(event.metadata);
        let mut guard = match self.events.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.len() >= self.max_entries {
            guard.pop_front();
        }
        guard.push_back(event);
        Ok(())
    }
}

/// No-op audit sink for isolated route tests that do not inspect audit records.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopAuditSink;

#[async_trait]
impl AuditSink for NoopAuditSink {
    async fn record(&self, _event: AuditEvent) -> Result<(), AppError> {
        Ok(())
    }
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
        let sanitized = sanitize_metadata(input.metadata);
        let event = AuditEvent {
            actor_user_id: input.actor_user_id,
            actor_device_id: input.actor_device_id,
            actor_ip: input.actor_ip,
            action: input.action,
            target_type: input.target_type.map(str::to_owned),
            target_id: input.target_id,
            metadata: sanitized,
            created_at: self.clock.now_utc(),
        };

        let user_hash = input.actor_user_id.map(|uid| self.user_id_hash(uid));
        info!(
            service = "gateway",
            action = input.action.as_str(),
            user_id_hash = user_hash.as_deref().unwrap_or("anonymous"),
            device_id = ?input.actor_device_id,
            target_type = input.target_type.unwrap_or("none"),
            "security audit event"
        );

        if let Err(err) = self.sink.record(event).await {
            error!(
                service = "gateway",
                action = input.action.as_str(),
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

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::{IpAddr, Ipv4Addr};
    use std::sync::{Arc, Mutex};

    use chrono::{TimeZone, Utc};
    use serde_json::json;
    use tracing::info;
    use tracing_subscriber::fmt::MakeWriter;
    use uuid::Uuid;

    use chat_common::clock::FixedClock;
    use chat_common::security::Redacted;

    use super::{AuditAction, AuditEventInput, AuditLogger, InMemoryAuditSink, sanitize_metadata};

    #[derive(Clone, Default)]
    struct SharedBuf(Arc<Mutex<Vec<u8>>>);

    struct BufWriter(Arc<Mutex<Vec<u8>>>);

    impl io::Write for BufWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for SharedBuf {
        type Writer = BufWriter;

        fn make_writer(&'a self) -> Self::Writer {
            BufWriter(Arc::clone(&self.0))
        }
    }

    #[test]
    fn sanitize_metadata_redacts_nested_pii_and_tokens() {
        // Arrange
        let raw = json!({
            "email": "alice@example.com",
            "password": "my-secret-password-123",
            "nested": {
                "refresh_token": "rt_raw_secret",
                "access_token": "eyJ_raw_jwt",
                "device_platform": "LINUX"
            },
            "attempts": 3
        });

        // Act
        let clean = sanitize_metadata(raw);

        // Assert
        let serialized = clean.to_string();
        assert!(!serialized.contains("alice@example.com"));
        assert!(!serialized.contains("my-secret-password-123"));
        assert!(!serialized.contains("rt_raw_secret"));
        assert!(!serialized.contains("eyJ_raw_jwt"));
        assert_eq!(clean["nested"]["device_platform"], "LINUX");
        assert_eq!(clean["attempts"], 3);
    }

    #[tokio::test]
    async fn zero_pii_json_log_scanner_confirms_zero_raw_secrets_in_tracing_output() {
        // Arrange
        let buffer = SharedBuf::default();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_writer(buffer.clone())
            .finish();

        let sink = Arc::new(InMemoryAuditSink::default());
        let fixed_time = Utc.with_ymd_and_hms(2026, 11, 22, 10, 0, 0).unwrap();
        let clock = Arc::new(FixedClock::new(fixed_time));
        let logger = AuditLogger::new(Arc::clone(&sink) as Arc<_>, clock, [42_u8; 32]);

        let raw_email = Redacted::new("sensitive.user@example.org".to_owned());
        let raw_password = Redacted::new("CorrectHorseBatteryStaple!".to_owned());
        let raw_refresh = Redacted::new("refresh_secret_987654321".to_owned());
        let raw_access = Redacted::new("jwt_access_secret_abcdef".to_owned());
        let user_id = Uuid::now_v7();
        let device_id = Uuid::now_v7();

        // Act
        let dispatch = tracing::Dispatch::new(subscriber);
        let guard = tracing::dispatcher::set_default(&dispatch);
        info!(
            service = "gateway",
            email = %raw_email,
            password = ?raw_password,
            refresh_token = %raw_refresh,
            access_token = ?raw_access,
            "auth attempt"
        );
        logger
            .log_event(AuditEventInput {
                actor_user_id: Some(user_id),
                actor_device_id: Some(device_id),
                actor_ip: Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10))),
                action: AuditAction::UserLoggedIn,
                target_type: Some("user_devices"),
                target_id: Some(device_id),
                metadata: json!({
                    "email": raw_email.expose(),
                    "refresh_token": raw_refresh.expose(),
                    "platform": "WINDOWS"
                }),
            })
            .await;
        drop(guard);

        // Assert
        let log_bytes = buffer.0.lock().unwrap().clone();
        let log_text = String::from_utf8(log_bytes).unwrap();
        assert!(!log_text.is_empty());
        assert!(!log_text.contains("sensitive.user@example.org"));
        assert!(!log_text.contains("CorrectHorseBatteryStaple!"));
        assert!(!log_text.contains("refresh_secret_987654321"));
        assert!(!log_text.contains("jwt_access_secret_abcdef"));
        assert!(log_text.contains("[REDACTED]"));

        let recorded = sink.snapshot();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].action, AuditAction::UserLoggedIn);
        assert_eq!(recorded[0].metadata["email"], "[REDACTED]");
        assert_eq!(recorded[0].metadata["refresh_token"], "[REDACTED]");
        assert_eq!(recorded[0].metadata["platform"], "WINDOWS");
    }
}

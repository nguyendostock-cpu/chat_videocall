//! Zero-PII `coturn` STUN/TURN-TLS and `APNs`/`FCM` push dispatch configurations.

use std::fmt;

use crate::env_lookup::{
    first_lookup, optional_env, parse_bool_lookup, parse_first_lookup, parse_lookup,
};
use crate::error::AppError;
use crate::security::Redacted;

/// Default public `coturn` domain (`US-037`).
pub const DEFAULT_TURN_DOMAIN: &str = "turn.localhost";
/// Default `coturn` authentication realm (`US-037`).
pub const DEFAULT_TURN_REALM: &str = "turn.localhost";
/// Minimum clamped TURN credential TTL in seconds (1 hour).
pub const MIN_TURN_TTL_SECS: u64 = 3_600;
/// Default TURN credential TTL in seconds (12 hours, `api-design.md` §3.2 F).
pub const DEFAULT_TURN_TTL_SECS: u64 = 43_200;
/// Maximum clamped TURN credential TTL in seconds (24 hours).
pub const MAX_TURN_TTL_SECS: u64 = 86_400;
/// Default per-allocation TURN bandwidth cap in bits/sec (3 Mbps).
pub const DEFAULT_TURN_MAX_BPS: u64 = 3_000_000;

/// Ephemeral `coturn` STUN/TURN-TLS HMAC-SHA1 credential configuration (`US-018`, `US-037`).
#[derive(Clone, PartialEq, Eq)]
pub struct TurnServerConfig {
    /// Shared HMAC secret (`TURN_SHARED_SECRET` / alias `TURN_AUTH_SECRET`).
    pub shared_secret: Option<Redacted<String>>,
    /// Public TURN hostname (`TURN_DOMAIN`, fallback `TURN_HOST`, default `"turn.localhost"`).
    pub domain: String,
    /// TURN authentication realm (`TURN_REALM`, default `"turn.localhost"`).
    pub realm: String,
    /// Ephemeral credential TTL in seconds (`TURN_TTL_SECS` / `TURN_CREDENTIAL_TTL_SECS`,
    /// default `43_200`, clamped `3_600..=86_400`).
    pub ttl_secs: u64,
    /// Per-allocation TURN bandwidth cap in bits/sec (`TURN_MAX_BPS`, default `3_000_000`).
    pub max_bps: u64,
}

impl Default for TurnServerConfig {
    fn default() -> Self {
        Self {
            shared_secret: None,
            domain: DEFAULT_TURN_DOMAIN.to_owned(),
            realm: DEFAULT_TURN_REALM.to_owned(),
            ttl_secs: DEFAULT_TURN_TTL_SECS,
            max_bps: DEFAULT_TURN_MAX_BPS,
        }
    }
}

impl fmt::Debug for TurnServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnServerConfig")
            .field("shared_secret", &self.shared_secret)
            .field("domain", &self.domain)
            .field("realm", &self.realm)
            .field("ttl_secs", &self.ttl_secs)
            .field("max_bps", &self.max_bps)
            .finish()
    }
}

impl TurnServerConfig {
    /// Loads TURN configuration from process environment variables.
    pub fn from_env() -> Result<Self, AppError> {
        Self::from_lookup(&optional_env)
    }

    /// Loads TURN configuration using an injectable environment lookup closure.
    pub fn from_lookup<F>(lookup: &F) -> Result<Self, AppError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let shared_secret =
            first_lookup(lookup, &["TURN_SHARED_SECRET", "TURN_AUTH_SECRET"]).map(Redacted::new);
        let domain = first_lookup(lookup, &["TURN_DOMAIN", "TURN_HOST"])
            .unwrap_or_else(|| DEFAULT_TURN_DOMAIN.to_owned());
        let realm = lookup("TURN_REALM").unwrap_or_else(|| DEFAULT_TURN_REALM.to_owned());
        let ttl_secs = parse_first_lookup(
            lookup,
            &["TURN_TTL_SECS", "TURN_CREDENTIAL_TTL_SECS"],
            DEFAULT_TURN_TTL_SECS,
        )?
        .clamp(MIN_TURN_TTL_SECS, MAX_TURN_TTL_SECS);
        let max_bps = parse_lookup(lookup, "TURN_MAX_BPS", DEFAULT_TURN_MAX_BPS)?;

        Ok(Self {
            shared_secret,
            domain,
            realm,
            ttl_secs,
            max_bps,
        })
    }
}

/// Zero-PII `APNs` `PushKit`/Alert and `FCM` High-Priority push dispatch config (`US-021`, `US-022`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PushDispatchConfig {
    /// Optional `APNs` HTTP/2 endpoint override (`APNS_PUSH_ENDPOINT`).
    pub apns_push_endpoint: Option<String>,
    /// `APNs` `VoIP` `PushKit` topic (`APNS_VOIP_TOPIC`).
    pub apns_voip_topic: Option<String>,
    /// Apple `APNs` signing key identifier (`APNS_KEY_ID`).
    pub apns_key_id: Option<String>,
    /// Apple Developer Team ID (`APNS_TEAM_ID`).
    pub apns_team_id: Option<String>,
    /// iOS/macOS App Bundle ID (`APNS_BUNDLE_ID`).
    pub apns_bundle_id: Option<String>,
    /// Apple `APNs` ES256 private key PEM (`APNS_PRIVATE_KEY_PEM`).
    pub apns_private_key_pem: Option<Redacted<String>>,
    /// Targets Apple `APNs` sandbox environment when `true` (`APNS_USE_SANDBOX`).
    pub apns_use_sandbox: bool,
    /// Optional `FCM` HTTP v1 endpoint override (`FCM_PUSH_ENDPOINT`).
    pub fcm_push_endpoint: Option<String>,
    /// Firebase Cloud Messaging project ID (`FCM_PROJECT_ID`).
    pub fcm_project_id: Option<String>,
    /// Firebase service account JSON credentials (`FCM_SERVICE_ACCOUNT_JSON`).
    pub fcm_service_account_json: Option<Redacted<String>>,
    /// Optional bearer token for push relay / test harness (`PUSH_AUTH_BEARER`).
    pub push_auth_bearer: Option<Redacted<String>>,
}

impl fmt::Debug for PushDispatchConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PushDispatchConfig")
            .field("apns_push_endpoint", &self.apns_push_endpoint)
            .field("apns_voip_topic", &self.apns_voip_topic)
            .field("apns_key_id", &self.apns_key_id)
            .field("apns_team_id", &self.apns_team_id)
            .field("apns_bundle_id", &self.apns_bundle_id)
            .field("apns_private_key_pem", &self.apns_private_key_pem)
            .field("apns_use_sandbox", &self.apns_use_sandbox)
            .field("fcm_push_endpoint", &self.fcm_push_endpoint)
            .field("fcm_project_id", &self.fcm_project_id)
            .field("fcm_service_account_json", &self.fcm_service_account_json)
            .field("push_auth_bearer", &self.push_auth_bearer)
            .finish()
    }
}

impl PushDispatchConfig {
    /// Loads push dispatch configuration from process environment variables.
    #[must_use]
    pub fn from_env() -> Self {
        Self::from_lookup(&optional_env)
    }

    /// Loads push dispatch configuration using an injectable environment lookup closure.
    #[must_use]
    pub fn from_lookup<F>(lookup: &F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        Self {
            apns_push_endpoint: lookup("APNS_PUSH_ENDPOINT"),
            apns_voip_topic: lookup("APNS_VOIP_TOPIC"),
            apns_key_id: lookup("APNS_KEY_ID"),
            apns_team_id: lookup("APNS_TEAM_ID"),
            apns_bundle_id: lookup("APNS_BUNDLE_ID"),
            apns_private_key_pem: lookup("APNS_PRIVATE_KEY_PEM").map(Redacted::new),
            apns_use_sandbox: parse_bool_lookup(lookup, "APNS_USE_SANDBOX", false),
            fcm_push_endpoint: lookup("FCM_PUSH_ENDPOINT"),
            fcm_project_id: lookup("FCM_PROJECT_ID"),
            fcm_service_account_json: lookup("FCM_SERVICE_ACCOUNT_JSON").map(Redacted::new),
            push_auth_bearer: lookup("PUSH_AUTH_BEARER").map(Redacted::new),
        }
    }
}

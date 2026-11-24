//! Phase 2 Call ICE/TURN & Store Safety REST endpoints & Zero-PII DTOs (`US-006`, `US-018`, `US-037`).

use std::fmt;

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::sfu::MAX_CALL_JOIN_TOKEN_TTL_SECS;
use crate::transport::{CoreErrorCode, TransportError};

use super::HttpClient;

/// Single STUN / TURN server descriptor returned by `GET /api/v1/calls/ice-servers`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IceServerResponse {
    pub urls: Vec<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub credential: Option<String>,
}

impl fmt::Debug for IceServerResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IceServerResponse")
            .field("urls", &self.urls)
            .field("username", &self.username.as_ref().map(|_| "[REDACTED]"))
            .field(
                "credential",
                &self.credential.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// `GET /api/v1/calls/ice-servers[?region=]` response payload (`api-design.md` §3.2 F).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IceServersResponse {
    pub ttl_secs: u64,
    pub ice_servers: Vec<IceServerResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_region: Option<String>,
    #[serde(default)]
    pub failover_applied: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback_regions: Vec<String>,
    #[serde(default)]
    pub turn_client_ip_bound: bool,
}

/// Fallback SFU signaling endpoint advertised for multi-region failover (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackSfuEndpoint {
    pub region: String,
    pub sfu_endpoint: String,
}

/// Media region directory entry returned by `GET /api/v1/calls/regions` (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRegionEndpointDto {
    pub region_code: String,
    pub display_name: String,
    pub sfu_signaling_endpoint: String,
    #[serde(default)]
    pub health_status: String,
    #[serde(default)]
    pub cpu_core_pct: u8,
    #[serde(default)]
    pub priority_weight: i16,
}

/// `GET /api/v1/calls/regions` response listing available Geo-SFU / TURN regions (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRegionsResponse {
    pub regions: Vec<MediaRegionEndpointDto>,
    #[serde(default)]
    pub default_region: Option<String>,
}

/// `POST /api/v1/reports` abuse/harassment report request (`US-006`, `api-design.md` §3.2 C).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct ReportAbuseRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    pub reason_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

impl fmt::Debug for ReportAbuseRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReportAbuseRequest")
            .field("target_user_id", &self.target_user_id)
            .field("conversation_id", &self.conversation_id)
            .field("message_id", &self.message_id)
            .field("reason_code", &self.reason_code)
            .field("details", &self.details.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// `POST /api/v1/reports` response (`201 Created`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportAbuseResponse {
    pub report_id: String,
    pub status: String,
}

/// `DELETE /api/v1/users/me` request (`US-006` AC#3 — Apple 5.1.1(v) & Google Play).
#[derive(Clone, Serialize)]
pub struct DeleteAccountRequest {
    pub current_password: String,
}

impl fmt::Debug for DeleteAccountRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeleteAccountRequest")
            .field("current_password", &"[REDACTED]")
            .finish()
    }
}

/// `POST /api/v1/calls/{call_id}/sfu-token` request (`US-025`, `US-026`, `api-design.md` §3.2 F).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueSfuTokenRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invite_user_ids: Vec<String>,
}

/// `POST /api/v1/calls/{call_id}/sfu-token[?region=]` response (`api-design.md` §3.2 F).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueSfuTokenResponse {
    pub room_id: String,
    #[serde(alias = "sfu_signaling_endpoint")]
    pub sfu_endpoint: String,
    pub call_join_token: String,
    pub expires_in_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_publish: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_screen_share: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default)]
    pub failover_applied: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback_sfu_endpoints: Vec<FallbackSfuEndpoint>,
    #[serde(default)]
    pub sframe_required: bool,
}

impl fmt::Debug for IssueSfuTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssueSfuTokenResponse")
            .field("room_id", &self.room_id)
            .field("sfu_endpoint", &self.sfu_endpoint)
            .field("call_join_token", &"[REDACTED]")
            .field("expires_in_secs", &self.expires_in_secs)
            .field("can_publish", &self.can_publish)
            .field("can_screen_share", &self.can_screen_share)
            .field("region", &self.region)
            .field("failover_applied", &self.failover_applied)
            .field("fallback_sfu_endpoints", &self.fallback_sfu_endpoints)
            .field("sframe_required", &self.sframe_required)
            .finish()
    }
}

#[derive(Serialize)]
struct RegionalSfuTokenBody<'a> {
    #[serde(flatten)]
    base: &'a IssueSfuTokenRequest,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferred_region: Option<&'a str>,
}

/// Validates a region code against `^[a-z0-9-]{2,32}$` (`api-design.md` §3.2 F).
pub fn validate_region_code(raw: &str) -> Result<&str, TransportError> {
    let trimmed = raw.trim();
    let len = trimmed.len();
    let valid_chars = trimmed
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if trimmed != raw || !(2..=32).contains(&len) || !valid_chars {
        return Err(TransportError::with_hint(
            CoreErrorCode::InvalidInput,
            "error.call.invalid_region",
            "region code must match ^[a-z0-9-]{2,32}$",
        )
        .with_retryable(false));
    }
    Ok(trimmed)
}

impl HttpClient {
    /// `GET /api/v1/calls/ice-servers` — fetches ephemeral HMAC-SHA1 STUN/TURN credentials.
    pub async fn get_ice_servers(&self) -> Result<IceServersResponse, TransportError> {
        self.get_ice_servers_for_region(None).await
    }

    /// `GET /api/v1/calls/ice-servers?region=<code?>` — fetches region-routed STUN/TURN
    /// credentials with automatic failover metadata (`US-044`, `SEC-G2-L01`).
    pub async fn get_ice_servers_for_region(
        &self,
        region: Option<&str>,
    ) -> Result<IceServersResponse, TransportError> {
        let mut url = self.build_url("/api/v1/calls/ice-servers")?;
        if let Some(raw_region) = region {
            let valid = validate_region_code(raw_region)?;
            url.query_pairs_mut().append_pair("region", valid);
        }
        self.send_json_authed_url(Method::GET, url, Option::<&()>::None, None)
            .await
    }

    /// `GET /api/v1/calls/regions` — discovers available Geo-SFU/TURN regions (`US-044`).
    pub async fn list_media_regions(&self) -> Result<MediaRegionsResponse, TransportError> {
        self.send_json_authed(
            Method::GET,
            "/api/v1/calls/regions",
            Option::<&()>::None,
            None,
        )
        .await
    }

    /// `POST /api/v1/calls/{call_id}/sfu-token` — requests a short-lived (`<= 300s`) Ed25519
    /// SFU `CallJoinToken` after RBAC and 16-participant capacity checks (`US-025`, `US-026`).
    pub async fn issue_sfu_token(
        &self,
        call_id: &str,
        req: &IssueSfuTokenRequest,
    ) -> Result<IssueSfuTokenResponse, TransportError> {
        self.issue_sfu_token_for_region(call_id, req, None).await
    }

    /// `POST /api/v1/calls/{call_id}/sfu-token?region=<code?>` — requests a region-aware SFU
    /// `CallJoinToken` with automatic failover metadata and `sframe_required` flag (`US-044`).
    pub async fn issue_sfu_token_for_region(
        &self,
        call_id: &str,
        req: &IssueSfuTokenRequest,
        preferred_region: Option<&str>,
    ) -> Result<IssueSfuTokenResponse, TransportError> {
        let trimmed = call_id.trim();
        if trimmed.is_empty()
            || trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.contains("..")
        {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "invalid call_id for SFU token request",
            ));
        }
        let mut url = self.build_url(&format!("/api/v1/calls/{trimmed}/sfu-token"))?;
        let valid_region = match preferred_region {
            Some(raw) => {
                let valid = validate_region_code(raw)?;
                url.query_pairs_mut().append_pair("region", valid);
                Some(valid)
            }
            None => None,
        };
        let body = RegionalSfuTokenBody {
            base: req,
            preferred_region: valid_region,
        };
        let resp: IssueSfuTokenResponse = self
            .send_json_authed_url(Method::POST, url, Some(&body), None)
            .await?;
        if resp.call_join_token.trim().is_empty()
            || resp.expires_in_secs == 0
            || resp.expires_in_secs > MAX_CALL_JOIN_TOKEN_TTL_SECS
        {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "invalid SFU call_join_token or TTL exceeding 300s",
            ));
        }
        Ok(resp)
    }

    /// `POST /api/v1/reports` — submits a Store Safety abuse/harassment report (`US-006`).
    pub async fn report_abuse(
        &self,
        req: &ReportAbuseRequest,
    ) -> Result<ReportAbuseResponse, TransportError> {
        self.send_json_authed(Method::POST, "/api/v1/reports", Some(req), None)
            .await
    }

    /// `DELETE /api/v1/users/me` — permanently deletes the authenticated account after password
    /// verification and clears local credentials upon `204 No Content` (`US-006`).
    pub async fn delete_account(&self, req: &DeleteAccountRequest) -> Result<(), TransportError> {
        self.send_empty_authed(Method::DELETE, "/api/v1/users/me", Some(req), None)
            .await?;
        self.clear_local_session();
        Ok(())
    }
}

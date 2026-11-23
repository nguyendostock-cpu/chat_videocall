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

/// `GET /api/v1/calls/ice-servers` response payload (`api-design.md` §3.2 F).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IceServersResponse {
    pub ttl_secs: u64,
    pub ice_servers: Vec<IceServerResponse>,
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

/// `POST /api/v1/calls/{call_id}/sfu-token` response (`api-design.md` §3.2 F).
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
            .finish()
    }
}

impl HttpClient {
    /// `GET /api/v1/calls/ice-servers` — fetches ephemeral HMAC-SHA1 STUN/TURN credentials.
    pub async fn get_ice_servers(&self) -> Result<IceServersResponse, TransportError> {
        self.send_json_authed(
            Method::GET,
            "/api/v1/calls/ice-servers",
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
        let path = format!("/api/v1/calls/{trimmed}/sfu-token");
        let resp: IssueSfuTokenResponse = self
            .send_json_authed(Method::POST, &path, Some(req), None)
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

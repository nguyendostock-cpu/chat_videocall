//! Types, DTOs and Parse-Don't-Validate inputs for `/api/v1/devices/*` (`US-002`, `US-021`).

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::Redacted;

/// Maximum length for APNs / `PushKit` / FCM push tokens.
const MAX_PUSH_TOKEN_LEN: usize = 4_096;

/// Database projection for an active user device.
#[derive(Debug, Clone, FromRow)]
pub struct DeviceRow {
    pub id: Uuid,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    pub last_seen_at: DateTime<Utc>,
}

/// Public JSON representation of a device (`GET /api/v1/devices`).
#[derive(Debug, Clone, Serialize)]
pub struct DeviceDto {
    pub device_id: Uuid,
    pub device_name: String,
    pub platform: String,
    pub app_version: String,
    pub last_seen_at: DateTime<Utc>,
    pub is_current: bool,
}

/// Response payload for `GET /api/v1/devices`.
#[derive(Debug, Clone, Serialize)]
pub struct ListDevicesResponse {
    pub devices: Vec<DeviceDto>,
}

/// Request payload for `PUT /api/v1/devices/current/push-token`.
#[derive(Clone, Deserialize)]
pub struct UpdatePushTokenRequest {
    pub push_token: Option<String>,
    pub voip_push_token: Option<String>,
}

impl fmt::Debug for UpdatePushTokenRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpdatePushTokenRequest")
            .field("has_push_token", &self.push_token.is_some())
            .field("has_voip_push_token", &self.voip_push_token.is_some())
            .finish()
    }
}

/// Validated, redacted push-token update payload.
#[derive(Debug)]
pub(crate) struct ValidatedPushTokenUpdate {
    pub(crate) push_token: Option<Redacted<String>>,
    pub(crate) voip_token: Option<Redacted<String>>,
}

impl ValidatedPushTokenUpdate {
    /// Parses and bounds-checks a raw [`UpdatePushTokenRequest`].
    pub(crate) fn parse(body: UpdatePushTokenRequest) -> Result<Self, AppError> {
        let push_token = body.push_token.map(Redacted::new);
        let voip_token = body.voip_push_token.map(Redacted::new);

        if push_token.is_none() && voip_token.is_none() {
            return Err(AppError::InvalidInput {
                message: "at least one of push_token or voip_push_token must be provided"
                    .to_owned(),
            });
        }

        let invalid_push = push_token
            .as_ref()
            .is_some_and(|t| t.expose().is_empty() || t.expose().len() > MAX_PUSH_TOKEN_LEN);
        let invalid_voip = voip_token
            .as_ref()
            .is_some_and(|t| t.expose().is_empty() || t.expose().len() > MAX_PUSH_TOKEN_LEN);

        if invalid_push || invalid_voip {
            return Err(AppError::InvalidInput {
                message: "push token length out of bounds".to_owned(),
            });
        }

        Ok(Self {
            push_token,
            voip_token,
        })
    }
}

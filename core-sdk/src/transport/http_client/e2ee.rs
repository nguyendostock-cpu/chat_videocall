//! Phase 4 E2EE `PreKey` Bundle & Group Sender Keys REST endpoints (`US-033`, `api-design.md` §3.2 G).
//!
//! All encrypted sender-key payloads are redacted in `Debug` to enforce Zero-PII logging.

use std::fmt;

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::transport::{CoreErrorCode, TransportError};

use super::HttpClient;

const MAX_OPK_UPLOAD_BATCH: usize = 100;
const MAX_SENDER_KEY_DISTRIBUTIONS: usize = 256;
const MIN_SENDER_KEY_FETCH_LIMIT: u32 = 1;
const MAX_SENDER_KEY_FETCH_LIMIT: u32 = 200;

/// Public X25519 Signed `PreKey` accompanied by its Ed25519 signature (`api-design.md` §3.2 G).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedPrekeyDto {
    pub key_id: u32,
    pub public_key_b64: String,
    pub signature_b64: String,
}

/// Public X25519 One-Time `PreKey` (`api-design.md` §3.2 G).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OneTimePrekeyDto {
    pub key_id: u32,
    pub public_key_b64: String,
}

/// `PUT /api/v1/e2ee/keys/prekey-bundle` request payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadPrekeyBundleRequest {
    pub identity_key_pub_b64: String,
    pub identity_dh_pub_b64: String,
    pub registration_id: u32,
    pub signed_prekey: SignedPrekeyDto,
    #[serde(default)]
    pub one_time_prekeys: Vec<OneTimePrekeyDto>,
}

/// `PUT /api/v1/e2ee/keys/prekey-bundle` response (`200 OK`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadPrekeyBundleResponse {
    pub device_id: String,
    pub identity_key_version: u32,
    pub signed_prekey_id: u32,
    pub available_one_time_prekeys: u32,
    pub updated_at: String,
}

/// Single remote device `PreKey` bundle returned by `GET /api/v1/e2ee/users/{user_id}/prekey-bundle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePrekeyBundleDto {
    pub device_id: String,
    pub registration_id: u32,
    pub identity_key_pub_b64: String,
    pub identity_dh_pub_b64: String,
    pub identity_key_version: u32,
    pub signed_prekey: SignedPrekeyDto,
    #[serde(default)]
    pub one_time_prekey: Option<OneTimePrekeyDto>,
}

/// `GET /api/v1/e2ee/users/{user_id}/prekey-bundle` response (`200 OK`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPrekeyBundleResponse {
    pub user_id: String,
    pub devices: Vec<DevicePrekeyBundleDto>,
}

/// Per-recipient encrypted Sender Key distribution item (`encrypted_sender_key_b64` redacted).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenderKeyDistributionItem {
    pub recipient_user_id: String,
    pub recipient_device_id: String,
    pub encrypted_sender_key_b64: String,
}

impl fmt::Debug for SenderKeyDistributionItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SenderKeyDistributionItem")
            .field("recipient_user_id", &self.recipient_user_id)
            .field("recipient_device_id", &self.recipient_device_id)
            .field("encrypted_sender_key_b64", &"[REDACTED]")
            .finish()
    }
}

/// `POST /api/v1/e2ee/conversations/{conversation_id}/sender-keys` request payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DistributeSenderKeysRequest {
    pub key_generation: u32,
    pub sframe_epoch: u32,
    pub enable_e2ee: bool,
    pub enable_sframe: bool,
    pub distributions: Vec<SenderKeyDistributionItem>,
}

/// `POST /api/v1/e2ee/conversations/{conversation_id}/sender-keys` response (`201 Created`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DistributeSenderKeysResponse {
    pub conversation_id: String,
    pub sender_device_id: String,
    pub key_generation: u32,
    pub sframe_epoch: u32,
    pub stored_count: u32,
    pub created_at: String,
}

/// Pending encrypted Sender Key record returned for the authenticated `(user_id, device_id)`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivedSenderKeyDistribution {
    pub id: u64,
    pub sender_user_id: String,
    pub sender_device_id: String,
    pub key_generation: u32,
    pub sframe_epoch: u32,
    pub encrypted_sender_key_b64: String,
    pub created_at: String,
}

impl fmt::Debug for ReceivedSenderKeyDistribution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReceivedSenderKeyDistribution")
            .field("id", &self.id)
            .field("sender_user_id", &self.sender_user_id)
            .field("sender_device_id", &self.sender_device_id)
            .field("key_generation", &self.key_generation)
            .field("sframe_epoch", &self.sframe_epoch)
            .field("encrypted_sender_key_b64", &"[REDACTED]")
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// `GET /api/v1/e2ee/conversations/{conversation_id}/sender-keys` response (`200 OK`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSenderKeysResponse {
    pub conversation_id: String,
    pub e2ee_enabled: bool,
    pub sframe_enabled: bool,
    pub current_sframe_epoch: u32,
    pub distributions: Vec<ReceivedSenderKeyDistribution>,
    #[serde(default)]
    pub next_since_id: Option<u64>,
}

impl HttpClient {
    /// `PUT /api/v1/e2ee/keys/prekey-bundle` — publishes the device's Identity/Signed/One-Time `PreKeys`.
    pub async fn upload_prekey_bundle(
        &self,
        req: &UploadPrekeyBundleRequest,
    ) -> Result<UploadPrekeyBundleResponse, TransportError> {
        if req.registration_id == 0 {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "E2EE registration_id must be > 0",
            ));
        }
        if req.one_time_prekeys.len() > MAX_OPK_UPLOAD_BATCH {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("one_time_prekeys batch exceeds max {MAX_OPK_UPLOAD_BATCH}"),
            ));
        }
        self.send_json_authed(
            Method::PUT,
            "/api/v1/e2ee/keys/prekey-bundle",
            Some(req),
            None,
        )
        .await
    }

    /// `GET /api/v1/e2ee/users/{user_id}/prekey-bundle[?device_id=]` — fetches peer `PreKey` bundle(s).
    pub async fn fetch_user_prekey_bundle(
        &self,
        user_id: &str,
        device_id: Option<&str>,
    ) -> Result<UserPrekeyBundleResponse, TransportError> {
        let uid = validate_path_segment(user_id, "user_id")?;
        let mut url = self.build_url(&format!("/api/v1/e2ee/users/{uid}/prekey-bundle"))?;
        if let Some(did) = device_id {
            let clean_did = validate_path_segment(did, "device_id")?;
            url.query_pairs_mut().append_pair("device_id", clean_did);
        }
        self.send_json_authed_url(Method::GET, url, Option::<&()>::None, None)
            .await
    }

    /// `POST /api/v1/e2ee/conversations/{conversation_id}/sender-keys` — distributes encrypted Sender Keys.
    pub async fn distribute_sender_keys(
        &self,
        conversation_id: &str,
        req: &DistributeSenderKeysRequest,
        idempotency_key: &str,
    ) -> Result<DistributeSenderKeysResponse, TransportError> {
        let cid = validate_path_segment(conversation_id, "conversation_id")?;
        if req.key_generation == 0 || req.sframe_epoch == 0 {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "key_generation and sframe_epoch must be >= 1",
            ));
        }
        if req.distributions.is_empty() || req.distributions.len() > MAX_SENDER_KEY_DISTRIBUTIONS {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                format!(
                    "sender-key distributions must be within 1..={MAX_SENDER_KEY_DISTRIBUTIONS}"
                ),
            ));
        }
        let path = format!("/api/v1/e2ee/conversations/{cid}/sender-keys");
        self.send_json_authed(Method::POST, &path, Some(req), Some(idempotency_key))
            .await
    }

    /// `GET /api/v1/e2ee/conversations/{conversation_id}/sender-keys[?since_id=&limit=]` — fetches
    /// pending encrypted Sender Keys addressed to the authenticated device.
    pub async fn fetch_sender_keys(
        &self,
        conversation_id: &str,
        since_id: Option<u64>,
        limit: Option<u32>,
    ) -> Result<PendingSenderKeysResponse, TransportError> {
        let cid = validate_path_segment(conversation_id, "conversation_id")?;
        let mut url = self.build_url(&format!("/api/v1/e2ee/conversations/{cid}/sender-keys"))?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(since) = since_id {
                pairs.append_pair("since_id", &since.to_string());
            }
            if let Some(raw_limit) = limit {
                let clamped =
                    raw_limit.clamp(MIN_SENDER_KEY_FETCH_LIMIT, MAX_SENDER_KEY_FETCH_LIMIT);
                pairs.append_pair("limit", &clamped.to_string());
            }
        }
        self.send_json_authed_url(Method::GET, url, Option::<&()>::None, None)
            .await
    }
}

fn validate_path_segment<'a>(raw: &'a str, label: &'static str) -> Result<&'a str, TransportError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("invalid {label} path segment"),
        ));
    }
    Ok(trimmed)
}

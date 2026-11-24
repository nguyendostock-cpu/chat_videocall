//! Wire DTOs and domain models for Phase 4 E2EE `PreKey` Bundles & Group Sender Keys (`US-033`, `WP-37`).
//!
//! All encrypted payloads are redacted in `Debug` to uphold Zero-PII logging.

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Maximum One-Time `PreKeys` accepted in a single upload (`api-design.md` §3.2 G).
pub const MAX_OPK_UPLOAD_BATCH: usize = 100;
/// Maximum total unclaimed One-Time `PreKeys` allowed per device (`429 QUOTA_EXCEEDED`).
pub const MAX_UNCLAIMED_OPKS_PER_DEVICE: usize = 200;
/// Maximum Sender Key distributions accepted in one `POST .../sender-keys` request.
pub const MAX_SENDER_KEY_DISTRIBUTIONS: usize = 256;
/// Maximum raw byte length of one encrypted Sender Key distribution payload (`4 KiB`).
pub const MAX_SENDER_KEY_PAYLOAD_BYTES: usize = 4_096;
/// Maximum raw byte length of `SendMessageRequest.e2ee_ciphertext` (`32 KiB`).
pub const MAX_E2EE_CIPHERTEXT_BYTES: usize = 32_768;
/// Default `GET .../sender-keys` fetch limit.
pub const DEFAULT_SENDER_KEY_FETCH_LIMIT: usize = 100;
/// Maximum `GET .../sender-keys` fetch limit (`1..=200`).
pub const MAX_SENDER_KEY_FETCH_LIMIT: usize = 200;
/// Retention TTL in days for pending `e2ee_sender_key_distributions` rows.
pub const SENDER_KEY_TTL_DAYS: i64 = 30;

/// Public X25519 Signed `PreKey` accompanied by its Ed25519 signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedPrekeyDto {
    pub key_id: u32,
    pub public_key_b64: String,
    pub signature_b64: String,
}

/// Public X25519 One-Time `PreKey`.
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
    pub device_id: Uuid,
    pub identity_key_version: u32,
    pub signed_prekey_id: u32,
    pub available_one_time_prekeys: u32,
    pub updated_at: DateTime<Utc>,
}

/// Single remote device `PreKey` bundle returned by `GET /api/v1/e2ee/users/{user_id}/prekey-bundle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePrekeyBundleDto {
    pub device_id: Uuid,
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
    pub user_id: Uuid,
    pub devices: Vec<DevicePrekeyBundleDto>,
}

/// Optional `?device_id=` filter on `GET /api/v1/e2ee/users/{user_id}/prekey-bundle`.
#[derive(Debug, Default, Deserialize)]
pub struct FetchPrekeyBundleQuery {
    pub device_id: Option<Uuid>,
}

/// Per-recipient encrypted Sender Key distribution item (`encrypted_sender_key_b64` redacted).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenderKeyDistributionItem {
    pub recipient_user_id: Uuid,
    pub recipient_device_id: Uuid,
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
    pub conversation_id: Uuid,
    pub sender_device_id: Uuid,
    pub key_generation: u32,
    pub sframe_epoch: u32,
    pub stored_count: u32,
    pub created_at: DateTime<Utc>,
}

/// Pending encrypted Sender Key record returned to `(claims.sub, claims.did)`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivedSenderKeyDistribution {
    pub id: u64,
    pub sender_user_id: Uuid,
    pub sender_device_id: Uuid,
    pub key_generation: u32,
    pub sframe_epoch: u32,
    pub encrypted_sender_key_b64: String,
    pub created_at: DateTime<Utc>,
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
    pub conversation_id: Uuid,
    pub e2ee_enabled: bool,
    pub sframe_enabled: bool,
    pub current_sframe_epoch: u32,
    pub distributions: Vec<ReceivedSenderKeyDistribution>,
    #[serde(default)]
    pub next_since_id: Option<u64>,
}

/// Query params for `GET /api/v1/e2ee/conversations/{conversation_id}/sender-keys`.
#[derive(Debug, Default, Deserialize)]
pub struct FetchSenderKeysQuery {
    pub since_id: Option<u64>,
    pub limit: Option<u32>,
}

/// Parsed and cryptographically verified `PreKey` bundle upload ready for persistence.
#[derive(Debug, Clone)]
pub struct ValidatedPrekeyBundle {
    pub registration_id: i32,
    pub identity_sign_pub: [u8; 32],
    pub identity_dh_pub: [u8; 32],
    pub spk_key_id: i32,
    pub spk_public_key: [u8; 32],
    pub spk_signature: [u8; 64],
    pub one_time_prekeys: Vec<(i32, [u8; 32])>,
}

/// Outcome returned by [`super::E2eeRepository::upsert_prekey_bundle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadPrekeyBundleOutcome {
    pub identity_key_version: u32,
    pub identity_key_changed: bool,
    pub signed_prekey_id: u32,
    pub available_one_time_prekeys: u32,
    pub updated_at: DateTime<Utc>,
}

/// Parsed encrypted Sender Key distribution item ready for DB storage.
#[derive(Clone)]
pub struct ValidatedSenderKeyItem {
    pub recipient_user_id: Uuid,
    pub recipient_device_id: Uuid,
    pub encrypted_payload: Vec<u8>,
}

impl fmt::Debug for ValidatedSenderKeyItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatedSenderKeyItem")
            .field("recipient_user_id", &self.recipient_user_id)
            .field("recipient_device_id", &self.recipient_device_id)
            .field("payload_len", &self.encrypted_payload.len())
            .finish()
    }
}

/// Validated `POST /api/v1/e2ee/conversations/{conversation_id}/sender-keys` command.
#[derive(Debug, Clone)]
pub struct ValidatedSenderKeyBatch {
    pub key_generation: i32,
    pub sframe_epoch: i32,
    pub enable_e2ee: bool,
    pub enable_sframe: bool,
    pub distributions: Vec<ValidatedSenderKeyItem>,
}

/// Conversation-level E2EE & `SFrame` policy persisted in `conversation_e2ee_state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConversationE2eeState {
    pub e2ee_enabled: bool,
    pub sframe_enabled: bool,
    pub current_sframe_epoch: u32,
}

impl Default for ConversationE2eeState {
    fn default() -> Self {
        Self {
            e2ee_enabled: false,
            sframe_enabled: false,
            current_sframe_epoch: 1,
        }
    }
}

/// Atomic ciphertext message allocation input used by `ws_dispatch/handlers.rs`.
#[derive(Clone)]
pub struct AllocateE2eeMessageInput {
    pub conversation_id: Uuid,
    pub sender_user_id: Uuid,
    pub sender_device_id: Uuid,
    pub client_msg_id: Uuid,
    pub msg_type: String,
    pub e2ee_ciphertext: Vec<u8>,
    pub reply_to_seq_id: Option<i64>,
    pub media_id: Option<Uuid>,
    pub now: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

impl fmt::Debug for AllocateE2eeMessageInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AllocateE2eeMessageInput")
            .field("conversation_id", &self.conversation_id)
            .field("client_msg_id", &self.client_msg_id)
            .field("ciphertext_len", &self.e2ee_ciphertext.len())
            .finish_non_exhaustive()
    }
}

/// Outcome of atomic E2EE ciphertext persistence into `messages`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocateE2eeMessageResult {
    pub server_msg_id: Uuid,
    pub seq_id: i64,
    pub timeline_epoch: i32,
    pub created_at: DateTime<Utc>,
    pub deduplicated: bool,
}

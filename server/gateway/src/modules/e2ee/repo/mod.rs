//! Repository abstraction for E2EE `PreKey` bundles, Sender Keys & ciphertext messages (`US-033`, `WP-37`).

mod in_memory_repo;
mod pg_messages;
mod pg_repo;
mod pg_sender_keys;

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;

use super::types::{
    AllocateE2eeMessageInput, AllocateE2eeMessageResult, ConversationE2eeState,
    DevicePrekeyBundleDto, PendingSenderKeysResponse, UploadPrekeyBundleOutcome,
    ValidatedPrekeyBundle, ValidatedSenderKeyBatch,
};

pub use in_memory_repo::InMemoryE2eeRepository;
pub use pg_repo::PgE2eeRepository;

/// Persistence boundary for E2EE public keys, encrypted Sender Keys, and ciphertext message storage.
#[async_trait]
pub trait E2eeRepository: Send + Sync + fmt::Debug {
    /// Atomically upserts a device's Identity Key, active Signed `PreKey`, and One-Time `PreKeys`.
    async fn upsert_prekey_bundle(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        bundle: &ValidatedPrekeyBundle,
        now: DateTime<Utc>,
    ) -> Result<UploadPrekeyBundleOutcome, AppError>;

    /// Fetches active (`revoked_at IS NULL`) `PreKey` bundle(s) for `target_user_id`,
    /// enforcing bidirectional `user_blocks` and atomically claiming 1 OPK per device.
    async fn fetch_user_prekey_bundles(
        &self,
        requester_user_id: Uuid,
        target_user_id: Uuid,
        filter_device_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<Vec<DevicePrekeyBundleDto>, AppError>;

    /// Persists encrypted Sender Key distributions after checking membership and active devices,
    /// and updates `conversation_e2ee_state`. Returns the number of stored rows.
    async fn store_sender_key_distributions(
        &self,
        conversation_id: Uuid,
        sender_user_id: Uuid,
        sender_device_id: Uuid,
        batch: &ValidatedSenderKeyBatch,
        now: DateTime<Utc>,
    ) -> Result<u32, AppError>;

    /// Fetches pending encrypted Sender Keys addressed strictly to `(recipient_user_id, recipient_device_id)`.
    async fn fetch_pending_sender_keys(
        &self,
        conversation_id: Uuid,
        recipient_user_id: Uuid,
        recipient_device_id: Uuid,
        since_id: i64,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<PendingSenderKeysResponse, AppError>;

    /// Reads `conversation_e2ee_state` (`e2ee_enabled`, `sframe_enabled`, `current_sframe_epoch`).
    async fn get_conversation_e2ee_state(
        &self,
        conversation_id: Uuid,
    ) -> Result<ConversationE2eeState, AppError>;

    /// Atomically allocates the next `seq_id` and persists an E2EE ciphertext message (`body_text = NULL`).
    async fn allocate_e2ee_message(
        &self,
        input: &AllocateE2eeMessageInput,
    ) -> Result<AllocateE2eeMessageResult, AppError>;
}

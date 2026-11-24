//! Phase 4 E2EE `PreKey` Bundle & Group Sender Keys Vertical Slice (`US-033`, `WP-37`).
//!
//! Server stores ONLY public keys (`e2ee_identity_keys`, `e2ee_signed_prekeys`,
//! `e2ee_one_time_prekeys`) and opaque encrypted Sender Keys (`e2ee_sender_key_distributions`).

mod domain;
mod handlers;
mod repo;
mod types;

pub use domain::{
    clamp_sender_key_limit, encode_b64, validate_e2ee_message_constraints,
    validate_sender_key_batch, validate_upload_prekey_bundle, verify_signed_prekey_signature,
};
pub use handlers::{
    E2eeState, distribute_sender_keys, fetch_pending_sender_keys, fetch_user_prekey_bundle, router,
    upload_prekey_bundle,
};
pub use repo::{E2eeRepository, InMemoryE2eeRepository, PgE2eeRepository};
pub use types::{
    AllocateE2eeMessageInput, AllocateE2eeMessageResult, ConversationE2eeState,
    DEFAULT_SENDER_KEY_FETCH_LIMIT, DevicePrekeyBundleDto, DistributeSenderKeysRequest,
    DistributeSenderKeysResponse, FetchPrekeyBundleQuery, FetchSenderKeysQuery,
    MAX_E2EE_CIPHERTEXT_BYTES, MAX_OPK_UPLOAD_BATCH, MAX_SENDER_KEY_DISTRIBUTIONS,
    MAX_SENDER_KEY_FETCH_LIMIT, MAX_SENDER_KEY_PAYLOAD_BYTES, MAX_UNCLAIMED_OPKS_PER_DEVICE,
    OneTimePrekeyDto, PendingSenderKeysResponse, ReceivedSenderKeyDistribution,
    SENDER_KEY_TTL_DAYS, SenderKeyDistributionItem, SignedPrekeyDto, UploadPrekeyBundleOutcome,
    UploadPrekeyBundleRequest, UploadPrekeyBundleResponse, UserPrekeyBundleResponse,
    ValidatedPrekeyBundle, ValidatedSenderKeyBatch, ValidatedSenderKeyItem,
};

#[cfg(test)]
mod tests;

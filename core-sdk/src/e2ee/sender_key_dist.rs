//! Group `SenderKeyDistribution` wire DTO & `SenderKeyState` ratcheted state (`US-033` AC#1).

use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use super::crypto::{Ed25519KeyPair, SecretKey32, decode_b64_fixed, encode_b64};
use super::error::E2eeError;
use super::skipped_keys::SkippedKeyCache;

/// Wire-serializable distribution payload sent to each group member over 1-1 Double Ratchet.
#[derive(Clone, Serialize, Deserialize)]
pub struct SenderKeyDistribution {
    pub conversation_id: String,
    pub sender_user_id: String,
    pub sender_device_id: String,
    pub key_generation: u32,
    pub sframe_epoch: u32,
    chain_key_b64: String,
    signing_pub_b64: String,
    pub iteration: u32,
}

impl SenderKeyDistribution {
    /// Serializes this distribution message to JSON bytes (for encryption inside 1-1 DR).
    pub fn to_bytes(&self) -> Result<Vec<u8>, E2eeError> {
        serde_json::to_vec(self).map_err(|_| E2eeError::InvalidEnvelope("sender key dist encode"))
    }

    /// Deserializes a distribution message decrypted from a 1-1 Double Ratchet envelope.
    pub fn from_bytes(raw: &[u8]) -> Result<Self, E2eeError> {
        let dist: Self = serde_json::from_slice(raw)
            .map_err(|_| E2eeError::InvalidEnvelope("sender key dist decode"))?;
        if dist.key_generation == 0 || dist.sframe_epoch == 0 {
            return Err(E2eeError::InvalidEnvelope(
                "sender key generation must be >= 1",
            ));
        }
        let _ = dist.chain_key()?;
        let _ = dist.signing_public_bytes()?;
        Ok(dist)
    }

    /// Extracts the 32-byte symmetric chain key wrapped in [`SecretKey32`].
    pub fn chain_key(&self) -> Result<SecretKey32, E2eeError> {
        Ok(SecretKey32::from_bytes(decode_b64_fixed::<32>(
            &self.chain_key_b64,
        )?))
    }

    /// Extracts the 32-byte Ed25519 verifying key.
    pub fn signing_public_bytes(&self) -> Result<[u8; 32], E2eeError> {
        decode_b64_fixed::<32>(&self.signing_pub_b64)
    }
}

impl Drop for SenderKeyDistribution {
    fn drop(&mut self) {
        self.chain_key_b64.zeroize();
    }
}

impl fmt::Debug for SenderKeyDistribution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SenderKeyDistribution")
            .field("conversation_id", &self.conversation_id)
            .field("sender_user_id", &self.sender_user_id)
            .field("sender_device_id", &self.sender_device_id)
            .field("key_generation", &self.key_generation)
            .field("sframe_epoch", &self.sframe_epoch)
            .field("chain_key", &"[REDACTED]")
            .field("iteration", &self.iteration)
            .finish_non_exhaustive()
    }
}

/// Ratcheted state for a single sender's key within a group conversation.
pub struct SenderKeyState {
    pub conversation_id: String,
    pub sender_user_id: String,
    pub sender_device_id: String,
    pub key_generation: u32,
    pub sframe_epoch: u32,
    pub(super) chain_key: SecretKey32,
    pub(super) signing_pub: [u8; 32],
    pub(super) signing_pair: Option<Ed25519KeyPair>,
    pub(super) iteration: u32,
    pub(super) skipped_keys: SkippedKeyCache<u32>,
}

impl fmt::Debug for SenderKeyState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SenderKeyState")
            .field("conversation_id", &self.conversation_id)
            .field("sender_device_id", &self.sender_device_id)
            .field("key_generation", &self.key_generation)
            .field("sframe_epoch", &self.sframe_epoch)
            .field("iteration", &self.iteration)
            .field("is_own_key", &self.signing_pair.is_some())
            .field("chain_key", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl SenderKeyState {
    /// Returns the current symmetric chain iteration counter.
    #[must_use]
    pub const fn iteration(&self) -> u32 {
        self.iteration
    }

    pub(super) fn generate_own(
        conversation_id: String,
        sender_user_id: String,
        sender_device_id: String,
        key_generation: u32,
        sframe_epoch: u32,
    ) -> Result<Self, E2eeError> {
        let chain_key = SecretKey32::random()?;
        let signing_pair = Ed25519KeyPair::generate()?;
        let signing_pub = *signing_pair.public_bytes();
        Ok(Self {
            conversation_id,
            sender_user_id,
            sender_device_id,
            key_generation,
            sframe_epoch,
            chain_key,
            signing_pub,
            signing_pair: Some(signing_pair),
            iteration: 0,
            skipped_keys: SkippedKeyCache::new(),
        })
    }

    pub(super) fn from_distribution(dist: &SenderKeyDistribution) -> Result<Self, E2eeError> {
        Ok(Self {
            conversation_id: dist.conversation_id.clone(),
            sender_user_id: dist.sender_user_id.clone(),
            sender_device_id: dist.sender_device_id.clone(),
            key_generation: dist.key_generation,
            sframe_epoch: dist.sframe_epoch,
            chain_key: dist.chain_key()?,
            signing_pub: dist.signing_public_bytes()?,
            signing_pair: None,
            iteration: dist.iteration,
            skipped_keys: SkippedKeyCache::new(),
        })
    }

    pub(super) fn export_distribution(&self) -> SenderKeyDistribution {
        SenderKeyDistribution {
            conversation_id: self.conversation_id.clone(),
            sender_user_id: self.sender_user_id.clone(),
            sender_device_id: self.sender_device_id.clone(),
            key_generation: self.key_generation,
            sframe_epoch: self.sframe_epoch,
            chain_key_b64: encode_b64(self.chain_key.as_bytes()),
            signing_pub_b64: encode_b64(&self.signing_pub),
            iteration: self.iteration,
        }
    }
}

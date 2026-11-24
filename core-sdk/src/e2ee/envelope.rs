//! Wire envelope `E2eeCipherEnvelope` (version `1`, `<= 32 KiB`, `api-design.md` §2.3).

use serde::{Deserialize, Serialize};

use super::crypto::{AEAD_NONCE_LEN, AEAD_TAG_LEN, decode_b64_fixed, decode_b64_vec, encode_b64};
use super::error::E2eeError;
use super::{E2EE_CIPHER_ENVELOPE_VERSION, MAX_E2EE_CIPHERTEXT_BYTES};

/// Cryptographic scheme carried inside [`E2eeCipherEnvelope`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum E2eeCipherScheme {
    /// Initial 1-1 message carrying X3DH handshake metadata + first Double Ratchet ciphertext.
    #[serde(rename = "X3DH_PREKEY")]
    X3dhPreKey,
    /// Ongoing 1-1 Double Ratchet encrypted message.
    #[serde(rename = "DOUBLE_RATCHET")]
    DoubleRatchet,
    /// Group E2EE message encrypted & signed with a Sender Key.
    #[serde(rename = "SENDER_KEY")]
    SenderKey,
}

impl E2eeCipherScheme {
    /// Canonical string representation used in AAD binding.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X3dhPreKey => "X3DH_PREKEY",
            Self::DoubleRatchet => "DOUBLE_RATCHET",
            Self::SenderKey => "SENDER_KEY",
        }
    }
}

/// Optional X3DH initial handshake metadata embedded in `X3DH_PREKEY` envelopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct X3dhWireMetadata {
    pub initiator_id_sign_pub_b64: String,
    pub initiator_id_dh_pub_b64: String,
    pub initiator_ephemeral_pub_b64: String,
    pub signed_prekey_id: u32,
}

/// Canonical wire envelope serialized inside `SendMessageRequest.e2ee_ciphertext` /
/// `MessageItem.e2ee_ciphertext` (`api-design.md` §2.3, `v = 1`, `<= 32 KiB`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2eeCipherEnvelope {
    pub v: u32,
    pub scheme: E2eeCipherScheme,
    pub sender_device_id: String,
    pub key_gen: u32,
    pub ratchet_pub_b64: String,
    pub counter: u32,
    pub prev_chain_len: u32,
    pub opk_id: Option<u32>,
    pub nonce_b64: String,
    pub ct_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x3dh: Option<X3dhWireMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig_b64: Option<String>,
}

/// Input parameters for constructing a validated [`E2eeCipherEnvelope`].
#[derive(Debug, Clone)]
pub struct EnvelopeBuildInput<'a> {
    pub scheme: E2eeCipherScheme,
    pub sender_device_id: &'a str,
    pub key_gen: u32,
    pub ratchet_pub: Option<&'a [u8; 32]>,
    pub counter: u32,
    pub prev_chain_len: u32,
    pub opk_id: Option<u32>,
    pub nonce: [u8; AEAD_NONCE_LEN],
    pub ciphertext: Vec<u8>,
    pub x3dh: Option<X3dhWireMetadata>,
    pub signature: Option<[u8; 64]>,
}

impl E2eeCipherEnvelope {
    /// Constructs a v1 envelope from raw cryptographic fields.
    #[must_use]
    pub fn build(input: EnvelopeBuildInput<'_>) -> Self {
        Self {
            v: E2EE_CIPHER_ENVELOPE_VERSION,
            scheme: input.scheme,
            sender_device_id: input.sender_device_id.to_owned(),
            key_gen: input.key_gen,
            ratchet_pub_b64: input
                .ratchet_pub
                .map_or_else(String::new, |k| encode_b64(k)),
            counter: input.counter,
            prev_chain_len: input.prev_chain_len,
            opk_id: input.opk_id,
            nonce_b64: encode_b64(&input.nonce),
            ct_b64: encode_b64(&input.ciphertext),
            x3dh: input.x3dh,
            sig_b64: input.signature.map(|s| encode_b64(&s)),
        }
    }

    /// Validates all envelope invariants (version, bounds, required base64 lengths).
    pub fn validate(&self) -> Result<(), E2eeError> {
        if self.v != E2EE_CIPHER_ENVELOPE_VERSION {
            return Err(E2eeError::UnsupportedEnvelopeVersion(self.v));
        }
        if self.sender_device_id.trim().is_empty() {
            return Err(E2eeError::InvalidEnvelope("empty sender_device_id"));
        }
        let _ = self.nonce_bytes()?;
        let ct = self.ciphertext_bytes()?;
        if ct.len() < AEAD_TAG_LEN {
            return Err(E2eeError::InvalidEnvelope(
                "ciphertext shorter than aead tag",
            ));
        }
        match self.scheme {
            E2eeCipherScheme::X3dhPreKey => {
                let _ = self.ratchet_public_bytes()?;
                if self.x3dh.is_none() {
                    return Err(E2eeError::InvalidEnvelope("missing x3dh metadata"));
                }
            }
            E2eeCipherScheme::DoubleRatchet => {
                let _ = self.ratchet_public_bytes()?;
            }
            E2eeCipherScheme::SenderKey => {
                if self.key_gen == 0 {
                    return Err(E2eeError::InvalidEnvelope(
                        "sender key generation must be >= 1",
                    ));
                }
                let _ = self.signature_bytes()?;
            }
        }
        Ok(())
    }

    /// Serializes the envelope into opaque wire bytes enforcing `0 < len <= 32 KiB`.
    pub fn encode_bytes(&self) -> Result<Vec<u8>, E2eeError> {
        self.validate()?;
        let encoded = serde_json::to_vec(self)
            .map_err(|_| E2eeError::InvalidEnvelope("json serialize failed"))?;
        if encoded.is_empty() {
            return Err(E2eeError::InvalidEnvelope("empty encoded envelope"));
        }
        if encoded.len() > MAX_E2EE_CIPHERTEXT_BYTES {
            return Err(E2eeError::EnvelopeTooLarge {
                size: encoded.len(),
                max: MAX_E2EE_CIPHERTEXT_BYTES,
            });
        }
        Ok(encoded)
    }

    /// Decodes and validates an envelope from opaque wire bytes (`<= 32 KiB`).
    pub fn decode_bytes(raw: &[u8]) -> Result<Self, E2eeError> {
        if raw.is_empty() {
            return Err(E2eeError::InvalidEnvelope("empty wire payload"));
        }
        if raw.len() > MAX_E2EE_CIPHERTEXT_BYTES {
            return Err(E2eeError::EnvelopeTooLarge {
                size: raw.len(),
                max: MAX_E2EE_CIPHERTEXT_BYTES,
            });
        }
        let envelope: Self = serde_json::from_slice(raw)
            .map_err(|_| E2eeError::InvalidEnvelope("malformed envelope json"))?;
        envelope.validate()?;
        Ok(envelope)
    }

    /// Decodes the 12-byte AEAD nonce.
    pub fn nonce_bytes(&self) -> Result<[u8; AEAD_NONCE_LEN], E2eeError> {
        decode_b64_fixed::<AEAD_NONCE_LEN>(&self.nonce_b64)
    }

    /// Decodes the ciphertext + 16-byte AEAD tag.
    pub fn ciphertext_bytes(&self) -> Result<Vec<u8>, E2eeError> {
        decode_b64_vec(&self.ct_b64)
    }

    /// Decodes the 32-byte X25519 DH ratchet public key.
    pub fn ratchet_public_bytes(&self) -> Result<[u8; 32], E2eeError> {
        decode_b64_fixed::<32>(&self.ratchet_pub_b64)
    }

    /// Decodes the 64-byte Ed25519 signature (required for `SENDER_KEY` envelopes).
    pub fn signature_bytes(&self) -> Result<[u8; 64], E2eeError> {
        let sig = self
            .sig_b64
            .as_deref()
            .ok_or(E2eeError::InvalidEnvelope("missing sender key signature"))?;
        decode_b64_fixed::<64>(sig)
    }

    /// Computes canonical AAD bytes binding all unencrypted header metadata to the AEAD tag.
    #[must_use]
    pub fn header_aad(&self) -> Vec<u8> {
        let mut aad = Vec::with_capacity(128);
        aad.extend_from_slice(b"chat-e2ee-env-v1");
        aad.extend_from_slice(&self.v.to_be_bytes());
        aad.extend_from_slice(self.scheme.as_str().as_bytes());
        aad.push(0);
        aad.extend_from_slice(self.sender_device_id.as_bytes());
        aad.push(0);
        aad.extend_from_slice(&self.key_gen.to_be_bytes());
        aad.extend_from_slice(self.ratchet_pub_b64.as_bytes());
        aad.push(0);
        aad.extend_from_slice(&self.counter.to_be_bytes());
        aad.extend_from_slice(&self.prev_chain_len.to_be_bytes());
        if let Some(opk) = self.opk_id {
            aad.push(1);
            aad.extend_from_slice(&opk.to_be_bytes());
        } else {
            aad.push(0);
        }
        aad
    }
}

#[cfg(test)]
#[path = "envelope_tests.rs"]
mod tests;

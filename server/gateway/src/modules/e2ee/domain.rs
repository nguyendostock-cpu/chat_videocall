//! Pure Functional Core for E2EE `PreKey` cryptographic verification & message constraints (`US-033`).

use std::collections::HashSet;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use ed25519_dalek::{Signature, Verifier as _, VerifyingKey};

use chat_common::error::AppError;

use super::types::{
    DEFAULT_SENDER_KEY_FETCH_LIMIT, DistributeSenderKeysRequest, MAX_E2EE_CIPHERTEXT_BYTES,
    MAX_OPK_UPLOAD_BATCH, MAX_SENDER_KEY_DISTRIBUTIONS, MAX_SENDER_KEY_FETCH_LIMIT,
    MAX_SENDER_KEY_PAYLOAD_BYTES, UploadPrekeyBundleRequest, ValidatedPrekeyBundle,
    ValidatedSenderKeyBatch, ValidatedSenderKeyItem,
};

const SPK_SIGNATURE_DOMAIN: &[u8] = b"chat-e2ee-v1-signed-prekey";

/// Encodes raw public-key or ciphertext bytes using standard RFC 4648 Base64.
#[must_use]
pub fn encode_b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Validates `PUT /api/v1/e2ee/keys/prekey-bundle` and verifies the Ed25519 Signed `PreKey` signature.
pub fn validate_upload_prekey_bundle(
    req: &UploadPrekeyBundleRequest,
) -> Result<ValidatedPrekeyBundle, AppError> {
    if req.registration_id == 0 {
        return Err(invalid("registration_id must be > 0"));
    }
    let registration_id =
        i32::try_from(req.registration_id).map_err(|_| invalid("registration_id exceeds i32"))?;
    if req.one_time_prekeys.len() > MAX_OPK_UPLOAD_BATCH {
        return Err(invalid("one_time_prekeys exceeds maximum batch of 100"));
    }

    let identity_sign_pub = decode_b64_fixed::<32>(&req.identity_key_pub_b64, "identity_key_pub")?;
    let identity_dh_pub = decode_b64_fixed::<32>(&req.identity_dh_pub_b64, "identity_dh_pub")?;
    let spk_key_id = i32::try_from(req.signed_prekey.key_id)
        .map_err(|_| invalid("signed_prekey.key_id exceeds i32"))?;
    let spk_public_key = decode_b64_fixed::<32>(
        &req.signed_prekey.public_key_b64,
        "signed_prekey.public_key",
    )?;
    let spk_signature =
        decode_b64_fixed::<64>(&req.signed_prekey.signature_b64, "signed_prekey.signature")?;

    verify_signed_prekey_signature(
        &identity_sign_pub,
        req.signed_prekey.key_id,
        &spk_public_key,
        &spk_signature,
    )?;

    let mut seen_ids = HashSet::with_capacity(req.one_time_prekeys.len());
    let mut one_time_prekeys = Vec::with_capacity(req.one_time_prekeys.len());
    for opk in &req.one_time_prekeys {
        let key_id = i32::try_from(opk.key_id).map_err(|_| invalid("opk key_id exceeds i32"))?;
        if !seen_ids.insert(key_id) {
            return Err(invalid("duplicate one_time_prekey key_id in batch"));
        }
        let pub_bytes = decode_b64_fixed::<32>(&opk.public_key_b64, "one_time_prekey.public_key")?;
        one_time_prekeys.push((key_id, pub_bytes));
    }

    Ok(ValidatedPrekeyBundle {
        registration_id,
        identity_sign_pub,
        identity_dh_pub,
        spk_key_id,
        spk_public_key,
        spk_signature,
        one_time_prekeys,
    })
}

/// Verifies the Ed25519 signature over the Signed `PreKey` using `identity_sign_pub`.
///
/// Accepts the domain-separated payload used by `core-sdk` (`"chat-e2ee-v1-signed-prekey" || key_id_be || spk_pub`)
/// as well as raw `spk_pub` signatures for interoperability with direct API tests.
pub fn verify_signed_prekey_signature(
    identity_sign_pub: &[u8; 32],
    key_id: u32,
    spk_public: &[u8; 32],
    signature_bytes: &[u8; 64],
) -> Result<(), AppError> {
    let verifying_key = VerifyingKey::from_bytes(identity_sign_pub)
        .map_err(|_| invalid("invalid Ed25519 identity_key_pub"))?;
    let signature = Signature::from_bytes(signature_bytes);

    let mut domain_msg = Vec::with_capacity(SPK_SIGNATURE_DOMAIN.len() + 4 + 32);
    domain_msg.extend_from_slice(SPK_SIGNATURE_DOMAIN);
    domain_msg.extend_from_slice(&key_id.to_be_bytes());
    domain_msg.extend_from_slice(spk_public);

    if verifying_key.verify(&domain_msg, &signature).is_ok()
        || verifying_key.verify(spk_public, &signature).is_ok()
    {
        return Ok(());
    }
    Err(invalid(
        "signed_prekey Ed25519 signature verification failed",
    ))
}

/// Validates `POST /api/v1/e2ee/conversations/{conversation_id}/sender-keys` payload bounds.
pub fn validate_sender_key_batch(
    req: &DistributeSenderKeysRequest,
) -> Result<ValidatedSenderKeyBatch, AppError> {
    if req.key_generation == 0 || req.sframe_epoch == 0 {
        return Err(invalid("key_generation and sframe_epoch must be >= 1"));
    }
    let key_generation =
        i32::try_from(req.key_generation).map_err(|_| invalid("key_generation exceeds i32"))?;
    let sframe_epoch =
        i32::try_from(req.sframe_epoch).map_err(|_| invalid("sframe_epoch exceeds i32"))?;

    if req.distributions.is_empty() || req.distributions.len() > MAX_SENDER_KEY_DISTRIBUTIONS {
        return Err(invalid("distributions count must be within 1..=256"));
    }

    let mut seen_devices = HashSet::with_capacity(req.distributions.len());
    let mut validated = Vec::with_capacity(req.distributions.len());
    for item in &req.distributions {
        if !seen_devices.insert(item.recipient_device_id) {
            return Err(invalid("duplicate recipient_device_id in distributions"));
        }
        let raw = decode_b64_vec(&item.encrypted_sender_key_b64, "encrypted_sender_key_b64")?;
        if raw.is_empty() {
            return Err(invalid("encrypted_sender_key_b64 must not be empty"));
        }
        if raw.len() > MAX_SENDER_KEY_PAYLOAD_BYTES {
            return Err(AppError::PayloadTooLarge {
                message: format!(
                    "encrypted_sender_key_b64 exceeds {MAX_SENDER_KEY_PAYLOAD_BYTES} bytes"
                ),
            });
        }
        validated.push(ValidatedSenderKeyItem {
            recipient_user_id: item.recipient_user_id,
            recipient_device_id: item.recipient_device_id,
            encrypted_payload: raw,
        });
    }

    Ok(ValidatedSenderKeyBatch {
        key_generation,
        sframe_epoch,
        enable_e2ee: req.enable_e2ee,
        enable_sframe: req.enable_sframe,
        distributions: validated,
    })
}

/// Clamps `GET /api/v1/e2ee/conversations/{id}/sender-keys?limit=` to `1..=200`.
#[must_use]
pub fn clamp_sender_key_limit(raw: Option<u32>) -> i64 {
    let bounded = raw.map_or(DEFAULT_SENDER_KEY_FETCH_LIMIT, |n| {
        usize::try_from(n)
            .unwrap_or(MAX_SENDER_KEY_FETCH_LIMIT)
            .clamp(1, MAX_SENDER_KEY_FETCH_LIMIT)
    });
    i64::try_from(bounded).unwrap_or(100)
}

/// Enforces E2EE message send constraints (`api-design.md` §3.2 G, `WP-37`, `SEC-G4-L01`).
///
/// - When `e2ee_ciphertext` is non-empty: `body_text` MUST be empty (`400 INVALID_INPUT`),
///   and ciphertext MUST be `<= 32_768` bytes (`413 PAYLOAD_TOO_LARGE`).
/// - When `conversation_e2ee_enabled == true` and `e2ee_ciphertext` is empty: any non-empty
///   plaintext `body_text` is rejected (`400 INVALID_INPUT`) across all `MessageType` variants
///   (including `TEXT` and `MEDIA` captions).
pub fn validate_e2ee_message_constraints(
    conversation_e2ee_enabled: bool,
    body_text: &str,
    e2ee_ciphertext: &[u8],
) -> Result<(), AppError> {
    if !e2ee_ciphertext.is_empty() {
        if !body_text.is_empty() {
            return Err(invalid(
                "body_text must be empty when e2ee_ciphertext is provided",
            ));
        }
        if e2ee_ciphertext.len() > MAX_E2EE_CIPHERTEXT_BYTES {
            return Err(AppError::PayloadTooLarge {
                message: format!("e2ee_ciphertext exceeds {MAX_E2EE_CIPHERTEXT_BYTES} bytes"),
            });
        }
        return Ok(());
    }
    if conversation_e2ee_enabled && !body_text.is_empty() {
        return Err(invalid(
            "plaintext body_text is forbidden in an E2EE-enabled conversation",
        ));
    }
    Ok(())
}

fn decode_b64_vec(encoded: &str, field: &str) -> Result<Vec<u8>, AppError> {
    let trimmed = encoded.trim();
    STANDARD
        .decode(trimmed)
        .or_else(|_| STANDARD_NO_PAD.decode(trimmed))
        .map_err(|_| AppError::InvalidInput {
            message: format!("invalid base64 in {field}"),
        })
}

fn decode_b64_fixed<const N: usize>(encoded: &str, field: &str) -> Result<[u8; N], AppError> {
    let bytes = decode_b64_vec(encoded, field)?;
    bytes.try_into().map_err(|_| AppError::InvalidInput {
        message: format!("{field} must decode to exactly {N} bytes"),
    })
}

fn invalid(msg: &str) -> AppError {
    AppError::InvalidInput {
        message: msg.to_owned(),
    }
}

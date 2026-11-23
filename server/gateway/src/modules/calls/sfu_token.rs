//! Ed25519 (`Algorithm::EdDSA`) `CallJoinToken` signer and pure validation logic (`US-025`, `WP-24`).

use std::fmt;

use ed25519_dalek::SigningKey;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;
use zeroize::Zeroize as _;

use chat_common::config::{MAX_SFU_JOIN_TOKEN_TTL_SECS, MIN_SFU_JOIN_TOKEN_TTL_SECS, SfuConfig};
use chat_common::error::AppError;
use chat_common::security::{CallJoinTokenClaims, MAX_CALL_JOIN_TOKEN_TTL_SECS, Redacted};
use chat_sfu_node::SfuTokenVerifier;

use super::types::{
    IssueSfuTokenRequest, MAX_CALL_ID_CHARS, MAX_ROOM_ID_CHARS, ValidatedSfuTokenInput,
};

const ED25519_PKCS8_V1_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// Input parameters required to sign a single Ed25519 SFU `CallJoinToken`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignCallJoinTokenParams {
    pub room_id: String,
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub can_publish: bool,
    pub can_screen_share: bool,
    pub now_unix_secs: i64,
    pub ttl_secs: u64,
}

/// Asymmetric Ed25519 (`Algorithm::EdDSA`-only) signer for SFU `CallJoinToken` JWTs (`TTL <= 300s`).
#[derive(Clone)]
pub struct CallJoinTokenSigner {
    encoding_key: EncodingKey,
    public_key_bytes: Option<[u8; 32]>,
    public_pem: Option<Vec<u8>>,
    issuer: String,
    audience: String,
}

impl fmt::Debug for CallJoinTokenSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallJoinTokenSigner")
            .field("encoding_key", &"[REDACTED]")
            .field("has_public_key_bytes", &self.public_key_bytes.is_some())
            .field("has_public_pem", &self.public_pem.is_some())
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .finish()
    }
}

impl CallJoinTokenSigner {
    /// Constructs a signer from a 32-byte Ed25519 seed (zeroizing stack material immediately).
    #[must_use]
    pub fn from_seed(
        mut seed: [u8; 32],
        issuer: impl Into<String>,
        audience: impl Into<String>,
    ) -> Self {
        let signing_key = SigningKey::from_bytes(&seed);
        let public_key_bytes = signing_key.verifying_key().to_bytes();

        let mut pkcs8_der = [0_u8; 48];
        let (prefix_slot, seed_slot) = pkcs8_der.split_at_mut(16);
        prefix_slot.copy_from_slice(&ED25519_PKCS8_V1_PREFIX);
        seed_slot.copy_from_slice(&seed);
        seed.zeroize();

        let encoding_key = EncodingKey::from_ed_der(&pkcs8_der);
        pkcs8_der.zeroize();

        Self {
            encoding_key,
            public_key_bytes: Some(public_key_bytes),
            public_pem: None,
            issuer: issuer.into(),
            audience: audience.into(),
        }
    }

    /// Constructs a signer from an Ed25519 PKCS#8 private PEM and matching SPKI public PEM.
    pub fn from_pem_pair(
        private_pem: &[u8],
        public_pem: &[u8],
        issuer: impl Into<String>,
        audience: impl Into<String>,
    ) -> Result<Self, AppError> {
        let encoding_key =
            EncodingKey::from_ed_pem(private_pem).map_err(|err| AppError::InvalidInput {
                message: format!("invalid SFU Ed25519 private PEM: {err}"),
            })?;
        Ok(Self {
            encoding_key,
            public_key_bytes: None,
            public_pem: Some(public_pem.to_vec()),
            issuer: issuer.into(),
            audience: audience.into(),
        })
    }

    /// Deterministically derives an Ed25519 signer from `SFU_SIGNING_SECRET`.
    #[must_use]
    pub fn from_sfu_secret(
        secret: &Redacted<String>,
        issuer: impl Into<String>,
        audience: impl Into<String>,
    ) -> Self {
        let mut seed = [0_u8; 32];
        let raw = secret.expose().trim();
        if let Ok(decoded) = hex::decode(raw)
            && decoded.len() == 32
        {
            seed.copy_from_slice(&decoded);
        } else {
            let mut hasher = Sha256::new();
            hasher.update(b"chat-sfu-join-token-ed25519:");
            hasher.update(raw.as_bytes());
            let digest = hasher.finalize();
            seed.copy_from_slice(&digest);
        }
        Self::from_seed(seed, issuer, audience)
    }

    /// Builds a matching [`SfuTokenVerifier`] for in-process verification (`WP-28a` & unit tests).
    pub fn to_verifier(&self) -> Result<SfuTokenVerifier, AppError> {
        if let Some(ref pub_bytes) = self.public_key_bytes {
            return Ok(SfuTokenVerifier::from_ed25519_public_bytes(
                pub_bytes,
                &self.issuer,
                &self.audience,
            ));
        }
        if let Some(ref pem) = self.public_pem {
            return SfuTokenVerifier::from_ed25519_public_pem(pem, &self.issuer, &self.audience)
                .map_err(AppError::from);
        }
        Err(AppError::ExternalUnavailable {
            service: "sfu_token_verifier",
        })
    }

    /// Signs a short-lived [`CallJoinTokenClaims`] JWT (`<= 300s`, `Algorithm::EdDSA`).
    pub fn sign_join_token(
        &self,
        params: &SignCallJoinTokenParams,
    ) -> Result<Redacted<String>, AppError> {
        if params.room_id.trim().is_empty() || params.room_id.len() > MAX_ROOM_ID_CHARS {
            return Err(AppError::InvalidInput {
                message: format!("room_id must be 1..={MAX_ROOM_ID_CHARS} characters"),
            });
        }
        let bounded_ttl = params
            .ttl_secs
            .clamp(MIN_SFU_JOIN_TOKEN_TTL_SECS, MAX_CALL_JOIN_TOKEN_TTL_SECS);
        let ttl_i64 = i64::try_from(bounded_ttl).unwrap_or(300);
        let claims = CallJoinTokenClaims {
            room_id: params.room_id.clone(),
            sub: params.user_id,
            did: params.device_id,
            can_publish: params.can_publish,
            can_screen_share: params.can_screen_share,
            iat: params.now_unix_secs,
            exp: params.now_unix_secs.saturating_add(ttl_i64),
            iss: self.issuer.clone(),
            aud: self.audience.clone(),
        };
        let token =
            jsonwebtoken::encode(&Header::new(Algorithm::EdDSA), &claims, &self.encoding_key)
                .map_err(|err| AppError::Internal(Box::new(err)))?;
        Ok(Redacted::new(token))
    }
}

/// Validates `{call_id}` path and [`IssueSfuTokenRequest`] body, clamping TTL `<= 300s`.
pub fn validate_sfu_token_request(
    raw_call_id: &str,
    req: &IssueSfuTokenRequest,
    cfg: &SfuConfig,
) -> Result<ValidatedSfuTokenInput, AppError> {
    let call_id = parse_token_identifier(raw_call_id, MAX_CALL_ID_CHARS, "call_id")?;
    let conversation_id = resolve_conversation_id(&call_id, req.conversation_id)?;
    let (room_id, explicit_room_id) = match req.room_id.as_deref() {
        Some(raw) => (
            parse_token_identifier(raw, MAX_ROOM_ID_CHARS, "room_id")?,
            true,
        ),
        None => (derive_scoped_room_id(conversation_id, &call_id), false),
    };
    let configured_max_ttl = cfg
        .join_token_ttl_secs
        .clamp(MIN_SFU_JOIN_TOKEN_TTL_SECS, MAX_SFU_JOIN_TOKEN_TTL_SECS)
        .min(MAX_CALL_JOIN_TOKEN_TTL_SECS);
    let ttl_secs = req
        .ttl_secs
        .unwrap_or(configured_max_ttl)
        .clamp(MIN_SFU_JOIN_TOKEN_TTL_SECS, configured_max_ttl);

    Ok(ValidatedSfuTokenInput {
        call_id,
        conversation_id,
        room_id,
        explicit_room_id,
        can_publish: req.can_publish.unwrap_or(true),
        can_screen_share: req.can_screen_share.unwrap_or(true),
        ttl_secs,
    })
}

/// Returns `true` when `room_id` belongs to the namespace reserved for `conversation_id` (`SEC-G3-H01`).
#[must_use]
pub fn is_room_id_scoped_to_conversation(room_id: &str, conversation_id: Uuid) -> bool {
    let exact = format!("sfu-{conversation_id}");
    if room_id == exact {
        return true;
    }
    let prefix = format!("{exact}-");
    room_id.starts_with(&prefix) && room_id.len() > prefix.len()
}

fn derive_scoped_room_id(conversation_id: Uuid, call_id: &str) -> String {
    let conv_text = conversation_id.to_string();
    if call_id == conv_text {
        return format!("sfu-{conv_text}");
    }
    let candidate = format!("sfu-{conv_text}-{call_id}");
    if candidate.len() <= MAX_ROOM_ID_CHARS {
        return candidate;
    }
    let digest = hex::encode(Sha256::digest(call_id.as_bytes()));
    let suffix = digest.get(..32).unwrap_or(&digest);
    format!("sfu-{conv_text}-{suffix}")
}

fn resolve_conversation_id(call_id: &str, explicit: Option<Uuid>) -> Result<Uuid, AppError> {
    if let Some(cid) = explicit {
        if cid.is_nil() {
            return Err(AppError::InvalidInput {
                message: "conversation_id must not be nil".to_owned(),
            });
        }
        return Ok(cid);
    }
    let parsed = Uuid::parse_str(call_id).map_err(|_| AppError::InvalidInput {
        message: "conversation_id is required when call_id is not a UUID".to_owned(),
    })?;
    if parsed.is_nil() {
        return Err(AppError::InvalidInput {
            message: "conversation_id must not be nil".to_owned(),
        });
    }
    Ok(parsed)
}

fn parse_token_identifier(
    raw: &str,
    max_len: usize,
    field: &'static str,
) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > max_len || trimmed.chars().any(char::is_control) {
        return Err(AppError::InvalidInput {
            message: format!("{field} must be 1..={max_len} non-control characters"),
        });
    }
    Ok(trimmed.to_owned())
}

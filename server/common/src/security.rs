//! Zero-PII `Redacted<T>` secret wrapper and Ed25519 (`Algorithm::EdDSA`-only) JWT codec.

use std::fmt;

use ed25519_dalek::SigningKey;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroize;

use crate::error::{AppError, ErrorCode};

/// Standard RFC 8410 PKCS#8 v1 ASN.1 prefix for a 32-byte Ed25519 private seed.
const ED25519_PKCS8_V1_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// Default short-lived Access Token TTL (15 minutes = 900 seconds, `ADR-004`).
pub const ACCESS_TOKEN_TTL_SECS: u64 = 900;
/// Maximum SFU Call Join Token TTL (5 minutes = 300 seconds, `api-design.md` §3.2 F).
pub const MAX_CALL_JOIN_TOKEN_TTL_SECS: u64 = 300;

/// Zero-PII secret wrapper: redacts `Debug`/`Display` output and zeroes RAM on drop.
#[derive(Clone)]
pub struct Redacted<T: Zeroize>(T);

impl<T: Zeroize> Redacted<T> {
    /// Wraps a sensitive value so it can never accidentally leak into logs.
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// Explicitly accesses the underlying secret at the point of cryptographic use.
    #[must_use]
    pub const fn expose(&self) -> &T {
        &self.0
    }
}

impl<T: Zeroize> From<T> for Redacted<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T: Zeroize> Zeroize for Redacted<T> {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize> Drop for Redacted<T> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl<T: Zeroize> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl<T: Zeroize + PartialEq> PartialEq for Redacted<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T: Zeroize + Eq> Eq for Redacted<T> {}

/// Ed25519 JWT claims for short-lived 15-minute user/device access tokens (`ADR-004`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessTokenClaims {
    /// Subject (`user_id`).
    pub sub: Uuid,
    /// Device ID (`user_devices.id`).
    pub did: Uuid,
    /// Monotonic session version (`user_devices.session_ver`) checked against `moka` cache.
    pub sver: u32,
    /// Issued-at Unix timestamp (seconds).
    pub iat: i64,
    /// Expiration Unix timestamp (seconds).
    pub exp: i64,
    /// Issuer.
    pub iss: String,
    /// Audience.
    pub aud: String,
}

/// Ed25519 JWT claims for GĐ3 SFU call join tokens (TTL `<= 5` minutes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallJoinTokenClaims {
    pub room_id: String,
    pub sub: Uuid,
    pub did: Uuid,
    pub can_publish: bool,
    pub can_screen_share: bool,
    pub iat: i64,
    pub exp: i64,
    pub iss: String,
    pub aud: String,
}

/// Asymmetric Ed25519 JWT signer & verifier hard-locked to `Algorithm::EdDSA`.
pub struct Ed25519JwtCodec {
    encoding_key: EncodingKey,
    decoding_key: DecodingKey,
    public_key_bytes: [u8; 32],
    issuer: String,
    audience: String,
}

impl fmt::Debug for Ed25519JwtCodec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ed25519JwtCodec")
            .field("encoding_key", &"[REDACTED]")
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .finish_non_exhaustive()
    }
}

impl Ed25519JwtCodec {
    /// Constructs a codec from a 32-byte Ed25519 private seed (zeroized immediately after DER encoding).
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

        let decoding_key = DecodingKey::from_ed_der(&public_key_bytes);

        Self {
            encoding_key,
            decoding_key,
            public_key_bytes,
            issuer: issuer.into(),
            audience: audience.into(),
        }
    }

    /// Constructs a codec from PKCS#8 PEM private key and SPKI PEM public key.
    pub fn from_pem(
        private_pem: &[u8],
        public_pem: &[u8],
        issuer: impl Into<String>,
        audience: impl Into<String>,
    ) -> Result<Self, AppError> {
        let encoding_key =
            EncodingKey::from_ed_pem(private_pem).map_err(|err| AppError::InvalidInput {
                message: format!("invalid Ed25519 private PEM: {err}"),
            })?;
        let decoding_key =
            DecodingKey::from_ed_pem(public_pem).map_err(|err| AppError::InvalidInput {
                message: format!("invalid Ed25519 public PEM: {err}"),
            })?;
        Ok(Self {
            encoding_key,
            decoding_key,
            public_key_bytes: [0_u8; 32],
            issuer: issuer.into(),
            audience: audience.into(),
        })
    }

    /// Raw 32-byte Ed25519 public key bytes (available when initialized via `from_seed`).
    #[must_use]
    pub const fn public_key_bytes(&self) -> &[u8; 32] {
        &self.public_key_bytes
    }

    /// Signs a short-lived `AccessTokenClaims` using `Algorithm::EdDSA`.
    pub fn issue_access_token(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        session_ver: u32,
        now_unix_secs: i64,
        ttl_secs: u64,
    ) -> Result<Redacted<String>, AppError> {
        let ttl_i64 = i64::try_from(ttl_secs).map_err(|_| AppError::InvalidInput {
            message: "token ttl overflow".to_owned(),
        })?;
        let claims = AccessTokenClaims {
            sub: user_id,
            did: device_id,
            sver: session_ver,
            iat: now_unix_secs,
            exp: now_unix_secs.saturating_add(ttl_i64),
            iss: self.issuer.clone(),
            aud: self.audience.clone(),
        };
        let header = Header::new(Algorithm::EdDSA);
        let token = jsonwebtoken::encode(&header, &claims, &self.encoding_key)
            .map_err(|err| AppError::Internal(Box::new(err)))?;
        Ok(Redacted::new(token))
    }

    /// Verifies an access token strictly with `Algorithm::EdDSA` and checks `exp` against `now_unix_secs`.
    pub fn verify_access_token(
        &self,
        token: &str,
        now_unix_secs: i64,
    ) -> Result<AccessTokenClaims, AppError> {
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.set_issuer(&[&self.issuer]);
        validation.set_audience(&[&self.audience]);
        validation.set_required_spec_claims(&["exp", "sub", "iss", "aud"]);
        // Checked explicitly below against the injectable Clock for deterministic tests.
        validation.validate_exp = false;

        let data =
            jsonwebtoken::decode::<AccessTokenClaims>(token, &self.decoding_key, &validation)
                .map_err(|_| AppError::Auth {
                    code: ErrorCode::Unauthenticated,
                })?;

        if data.header.alg != Algorithm::EdDSA || data.claims.exp <= now_unix_secs {
            return Err(AppError::Auth {
                code: ErrorCode::Unauthenticated,
            });
        }

        Ok(data.claims)
    }
}

/// Computes a 32-byte RFC 2104 HMAC-SHA256 authentication tag over `message`.
#[must_use]
pub fn compute_hmac_sha256(secret: &[u8], message: &[u8]) -> [u8; 32] {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret);
    let tag = ring::hmac::sign(&key, message);
    let mut out = [0_u8; 32];
    if let Ok(fixed) = <[u8; 32]>::try_from(tag.as_ref()) {
        out = fixed;
    }
    out
}

/// Verifies a 32-byte HMAC-SHA256 authentication tag in constant time.
#[must_use]
pub fn verify_hmac_sha256(secret: &[u8], message: &[u8], tag: &[u8]) -> bool {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret);
    ring::hmac::verify(&key, message, tag).is_ok()
}

#[cfg(test)]
#[path = "security_tests.rs"]
mod tests;

//! `CallJoinTokenClaims` verification locked strictly to `Algorithm::EdDSA` (`ADR-009`).

use std::fmt;

use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use uuid::Uuid;

pub use chat_common::security::{CallJoinTokenClaims, MAX_CALL_JOIN_TOKEN_TTL_SECS};

use crate::backend::SfuError;

/// Minimum allowed `CallJoinToken` lifetime in seconds (`60s`).
pub const MIN_CALL_JOIN_TOKEN_TTL_SECS: u64 = 60;
/// Maximum allowed forward clock skew on `iat` in seconds (`30s`).
pub const MAX_TOKEN_CLOCK_SKEW_SECS: i64 = 30;

/// Parameters required to issue a short-lived SFU join token (`<= 300s`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallJoinTokenRequest {
    pub room_id: String,
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub can_publish: bool,
    pub can_screen_share: bool,
    pub ttl_secs: u64,
}

impl CallJoinTokenRequest {
    /// Validates room identifier and hard `60..=300s` TTL bounds prior to signing.
    pub fn validate(&self) -> Result<(), SfuError> {
        if self.room_id.trim().is_empty() {
            return Err(SfuError::InvalidInput {
                message: "room_id must not be empty".to_owned(),
            });
        }
        if !(MIN_CALL_JOIN_TOKEN_TTL_SECS..=MAX_CALL_JOIN_TOKEN_TTL_SECS).contains(&self.ttl_secs) {
            return Err(SfuError::InvalidInput {
                message: format!(
                    "ttl_secs must be within {MIN_CALL_JOIN_TOKEN_TTL_SECS}..={MAX_CALL_JOIN_TOKEN_TTL_SECS}"
                ),
            });
        }
        Ok(())
    }
}

/// Ed25519 (`Algorithm::EdDSA`-only) verifier for SFU `CallJoinToken` JWTs.
#[derive(Clone)]
pub struct SfuTokenVerifier {
    decoding_key: DecodingKey,
    issuer: String,
    audience: String,
}

impl fmt::Debug for SfuTokenVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SfuTokenVerifier")
            .field("decoding_key", &"[REDACTED]")
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .finish()
    }
}

impl SfuTokenVerifier {
    /// Creates a verifier from an Ed25519 SPKI PEM public key.
    pub fn from_ed25519_public_pem(
        public_pem: &[u8],
        issuer: impl Into<String>,
        audience: impl Into<String>,
    ) -> Result<Self, SfuError> {
        let decoding_key =
            DecodingKey::from_ed_pem(public_pem).map_err(|err| SfuError::InvalidInput {
                message: format!("invalid SFU Ed25519 public PEM: {err}"),
            })?;
        Ok(Self {
            decoding_key,
            issuer: issuer.into(),
            audience: audience.into(),
        })
    }

    /// Creates a verifier from raw 32-byte Ed25519 public key bytes.
    #[must_use]
    pub fn from_ed25519_public_bytes(
        public_key_bytes: &[u8; 32],
        issuer: impl Into<String>,
        audience: impl Into<String>,
    ) -> Self {
        Self {
            decoding_key: DecodingKey::from_ed_der(public_key_bytes),
            issuer: issuer.into(),
            audience: audience.into(),
        }
    }

    /// Verifies a `CallJoinToken` strictly with `Algorithm::EdDSA` against `expected_room_id`
    /// and an injectable Unix timestamp (`now_unix_secs`).
    pub fn verify_join_token(
        &self,
        token: &str,
        expected_room_id: &str,
        now_unix_secs: i64,
    ) -> Result<CallJoinTokenClaims, SfuError> {
        if token.trim().is_empty() {
            return Err(SfuError::Unauthorized {
                reason: "missing_call_join_token",
            });
        }
        if expected_room_id.trim().is_empty() {
            return Err(SfuError::InvalidInput {
                message: "expected_room_id must not be empty".to_owned(),
            });
        }

        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.set_issuer(&[&self.issuer]);
        validation.set_audience(&[&self.audience]);
        validation.set_required_spec_claims(&["exp", "iat", "sub", "iss", "aud"]);
        // Checked deterministically against `now_unix_secs` below.
        validation.validate_exp = false;

        let data =
            jsonwebtoken::decode::<CallJoinTokenClaims>(token, &self.decoding_key, &validation)
                .map_err(|_| SfuError::Unauthorized {
                    reason: "invalid_call_join_token",
                })?;

        if data.header.alg != Algorithm::EdDSA {
            return Err(SfuError::Unauthorized {
                reason: "invalid_token_algorithm",
            });
        }
        validate_join_claims_window(&data.claims, expected_room_id, now_unix_secs)?;
        Ok(data.claims)
    }

    /// Verifies a `CallJoinToken` and additionally binds `sub` and `did` to the calling peer.
    pub fn verify_join_token_for_peer(
        &self,
        token: &str,
        expected_room_id: &str,
        expected_user_id: Uuid,
        expected_device_id: Uuid,
        now_unix_secs: i64,
    ) -> Result<CallJoinTokenClaims, SfuError> {
        let claims = self.verify_join_token(token, expected_room_id, now_unix_secs)?;
        if claims.sub != expected_user_id {
            return Err(SfuError::Unauthorized {
                reason: "subject_mismatch",
            });
        }
        if claims.did != expected_device_id {
            return Err(SfuError::Unauthorized {
                reason: "device_mismatch",
            });
        }
        Ok(claims)
    }
}

/// Validates room binding, clock window, and hard `<= 300s` TTL invariant on `CallJoinTokenClaims`.
pub fn validate_join_claims_window(
    claims: &CallJoinTokenClaims,
    expected_room_id: &str,
    now_unix_secs: i64,
) -> Result<(), SfuError> {
    if claims.room_id != expected_room_id {
        return Err(SfuError::Unauthorized {
            reason: "room_id_mismatch",
        });
    }
    if claims.exp <= now_unix_secs {
        return Err(SfuError::Unauthorized {
            reason: "token_expired",
        });
    }
    if claims.iat > now_unix_secs.saturating_add(MAX_TOKEN_CLOCK_SKEW_SECS) {
        return Err(SfuError::Unauthorized {
            reason: "token_not_yet_valid",
        });
    }
    let max_ttl = i64::try_from(MAX_CALL_JOIN_TOKEN_TTL_SECS).unwrap_or(300);
    let lifetime = claims.exp.saturating_sub(claims.iat);
    if lifetime <= 0 || lifetime > max_ttl {
        return Err(SfuError::Unauthorized {
            reason: "token_ttl_out_of_bounds",
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;

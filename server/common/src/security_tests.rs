use jsonwebtoken::{Algorithm, EncodingKey, Header};
use uuid::Uuid;

use super::{ACCESS_TOKEN_TTL_SECS, AccessTokenClaims, Ed25519JwtCodec, Redacted};
use crate::error::{AppError, ErrorCode};

#[test]
fn redacted_wrapper_masks_debug_and_display_output() {
    // Arrange
    let secret = Redacted::new("super-secret-refresh-token-12345".to_owned());

    // Act
    let debug_out = format!("{secret:?}");
    let display_out = format!("{secret}");

    // Assert
    assert_eq!(debug_out, "[REDACTED]");
    assert_eq!(display_out, "[REDACTED]");
    assert!(!debug_out.contains("super-secret"));
    assert!(!display_out.contains("super-secret"));
    assert_eq!(secret.expose(), "super-secret-refresh-token-12345");
}

#[test]
fn eddsa_jwt_roundtrip_and_expiration_check_succeed() {
    // Arrange
    let codec = Ed25519JwtCodec::from_seed([7_u8; 32], "chat-server", "chat-client");
    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let now = 1_763_769_600_i64;

    // Act
    let token = codec
        .issue_access_token(user_id, device_id, 3, now, ACCESS_TOKEN_TTL_SECS)
        .expect("issue must succeed");
    let verified = codec
        .verify_access_token(token.expose(), now + 60)
        .expect("verify before expiry must succeed");
    let expired = codec.verify_access_token(token.expose(), now + 901);

    // Assert
    assert_eq!(verified.sub, user_id);
    assert_eq!(verified.did, device_id);
    assert_eq!(verified.sver, 3);
    assert!(matches!(
        expired,
        Err(AppError::Auth {
            code: ErrorCode::Unauthenticated
        })
    ));
}

#[test]
fn eddsa_verifier_rejects_hs256_algorithm_confusion_attack() {
    // Arrange
    let codec = Ed25519JwtCodec::from_seed([9_u8; 32], "chat-server", "chat-client");
    let now = 1_763_769_600_i64;
    let forged_claims = AccessTokenClaims {
        sub: Uuid::now_v7(),
        did: Uuid::now_v7(),
        sver: 1,
        iat: now,
        exp: now + 900,
        iss: "chat-server".to_owned(),
        aud: "chat-client".to_owned(),
    };
    let hs256_key = EncodingKey::from_secret(codec.public_key_bytes());
    let forged_token =
        jsonwebtoken::encode(&Header::new(Algorithm::HS256), &forged_claims, &hs256_key)
            .expect("forged hs256 encode");

    // Act
    let result = codec.verify_access_token(&forged_token, now + 10);

    // Assert
    assert!(matches!(
        result,
        Err(AppError::Auth {
            code: ErrorCode::Unauthenticated
        })
    ));
}

#[test]
fn eddsa_verifier_rejects_token_signed_by_different_key() {
    // Arrange
    let issuer_codec = Ed25519JwtCodec::from_seed([1_u8; 32], "chat-server", "chat-client");
    let verifier_codec = Ed25519JwtCodec::from_seed([2_u8; 32], "chat-server", "chat-client");
    let now = 1_763_769_600_i64;
    let token = issuer_codec
        .issue_access_token(Uuid::now_v7(), Uuid::now_v7(), 1, now, 900)
        .expect("issue must succeed");

    // Act
    let result = verifier_codec.verify_access_token(token.expose(), now + 5);

    // Assert
    assert!(matches!(
        result,
        Err(AppError::Auth {
            code: ErrorCode::Unauthenticated
        })
    ));
}

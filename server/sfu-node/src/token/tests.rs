use jsonwebtoken::{Algorithm, EncodingKey, Header};
use uuid::Uuid;

use chat_common::security::Ed25519JwtCodec;

use super::{CallJoinTokenClaims, CallJoinTokenRequest, SfuError, SfuTokenVerifier};

fn sign_test_join_token(seed: [u8; 32], claims: &CallJoinTokenClaims) -> (String, [u8; 32]) {
    let codec = Ed25519JwtCodec::from_seed(seed, "chat-gateway", "chat-sfu");
    let pub_bytes = *codec.public_key_bytes();

    let mut pkcs8 = [
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0,
    ];
    pkcs8[16..].copy_from_slice(&seed);
    let enc = EncodingKey::from_ed_der(&pkcs8);
    let token = jsonwebtoken::encode(&Header::new(Algorithm::EdDSA), claims, &enc)
        .expect("encode join token");
    (token, pub_bytes)
}

fn sample_claims(now: i64, ttl_secs: i64, room_id: &str) -> CallJoinTokenClaims {
    CallJoinTokenClaims {
        room_id: room_id.to_owned(),
        sub: Uuid::now_v7(),
        did: Uuid::now_v7(),
        can_publish: true,
        can_screen_share: false,
        iat: now,
        exp: now + ttl_secs,
        iss: "chat-gateway".to_owned(),
        aud: "chat-sfu".to_owned(),
    }
}

#[test]
fn join_token_verifier_accepts_valid_eddsa_token_and_rejects_wrong_room_or_ttl() {
    // Arrange
    let now = 1_763_900_000_i64;
    let claims = sample_claims(now, 300, "room-alpha");
    let (token, pub_bytes) = sign_test_join_token([0x11_u8; 32], &claims);
    let verifier =
        SfuTokenVerifier::from_ed25519_public_bytes(&pub_bytes, "chat-gateway", "chat-sfu");

    // Act
    let ok = verifier.verify_join_token(&token, "room-alpha", now + 299);
    let wrong_room = verifier.verify_join_token(&token, "room-beta", now + 30);
    let expired = verifier.verify_join_token(&token, "room-alpha", now + 300);

    // Assert
    assert!(ok.is_ok());
    assert!(matches!(
        wrong_room,
        Err(SfuError::Unauthorized {
            reason: "room_id_mismatch"
        })
    ));
    assert!(matches!(
        expired,
        Err(SfuError::Unauthorized {
            reason: "token_expired"
        })
    ));
}

#[test]
fn join_token_verifier_rejects_over_300s_ttl_and_future_iat() {
    // Arrange
    let now = 1_763_900_000_i64;
    let over_ttl = sample_claims(now, 301, "room-ttl");
    let zero_ttl = sample_claims(now, 0, "room-ttl");
    let future_iat = sample_claims(now + 60, 120, "room-ttl");

    let (over_tok, pub_bytes) = sign_test_join_token([0x22_u8; 32], &over_ttl);
    let (zero_tok, _) = sign_test_join_token([0x22_u8; 32], &zero_ttl);
    let (future_tok, _) = sign_test_join_token([0x22_u8; 32], &future_iat);
    let verifier =
        SfuTokenVerifier::from_ed25519_public_bytes(&pub_bytes, "chat-gateway", "chat-sfu");

    // Act & Assert
    assert!(matches!(
        verifier.verify_join_token(&over_tok, "room-ttl", now + 10),
        Err(SfuError::Unauthorized {
            reason: "token_ttl_out_of_bounds"
        })
    ));
    assert!(matches!(
        verifier.verify_join_token(&zero_tok, "room-ttl", now - 10),
        Err(SfuError::Unauthorized {
            reason: "token_ttl_out_of_bounds"
        })
    ));
    assert!(matches!(
        verifier.verify_join_token(&future_tok, "room-ttl", now),
        Err(SfuError::Unauthorized {
            reason: "token_not_yet_valid"
        })
    ));
}

#[test]
fn join_token_verifier_blocks_hs256_alg_confusion_wrong_key_and_peer_mismatch() {
    // Arrange
    let now = 1_763_900_000_i64;
    let claims = sample_claims(now, 240, "room-sec");
    let (valid_tok, pub_bytes) = sign_test_join_token([0x33_u8; 32], &claims);
    let verifier =
        SfuTokenVerifier::from_ed25519_public_bytes(&pub_bytes, "chat-gateway", "chat-sfu");

    let hs256_key = EncodingKey::from_secret(&pub_bytes);
    let forged_hs256 = jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &hs256_key)
        .expect("encode forged hs256");

    let other_verifier =
        SfuTokenVerifier::from_ed25519_public_bytes(&[0x44_u8; 32], "chat-gateway", "chat-sfu");
    let wrong_aud_verifier =
        SfuTokenVerifier::from_ed25519_public_bytes(&pub_bytes, "chat-gateway", "other-sfu");

    // Act & Assert
    assert!(matches!(
        verifier.verify_join_token(&forged_hs256, "room-sec", now + 5),
        Err(SfuError::Unauthorized { .. })
    ));
    assert!(matches!(
        other_verifier.verify_join_token(&valid_tok, "room-sec", now + 5),
        Err(SfuError::Unauthorized { .. })
    ));
    assert!(matches!(
        wrong_aud_verifier.verify_join_token(&valid_tok, "room-sec", now + 5),
        Err(SfuError::Unauthorized { .. })
    ));
    assert!(matches!(
        verifier.verify_join_token("", "room-sec", now + 5),
        Err(SfuError::Unauthorized {
            reason: "missing_call_join_token"
        })
    ));
    assert!(matches!(
        verifier.verify_join_token_for_peer(
            &valid_tok,
            "room-sec",
            Uuid::now_v7(),
            claims.did,
            now + 5
        ),
        Err(SfuError::Unauthorized {
            reason: "subject_mismatch"
        })
    ));
    assert!(matches!(
        verifier.verify_join_token_for_peer(
            &valid_tok,
            "room-sec",
            claims.sub,
            Uuid::now_v7(),
            now + 5
        ),
        Err(SfuError::Unauthorized {
            reason: "device_mismatch"
        })
    ));
    assert!(
        verifier
            .verify_join_token_for_peer(&valid_tok, "room-sec", claims.sub, claims.did, now + 5)
            .is_ok()
    );
    assert!(!format!("{verifier:?}").contains("33"));
}

#[test]
fn join_token_request_validates_ttl_and_room_id() {
    let valid = CallJoinTokenRequest {
        room_id: "room-ok".to_owned(),
        user_id: Uuid::now_v7(),
        device_id: Uuid::now_v7(),
        can_publish: true,
        can_screen_share: true,
        ttl_secs: 300,
    };
    let too_long = CallJoinTokenRequest {
        ttl_secs: 301,
        ..valid.clone()
    };
    let empty_room = CallJoinTokenRequest {
        room_id: "   ".to_owned(),
        ..valid.clone()
    };

    assert!(valid.validate().is_ok());
    assert!(matches!(
        too_long.validate(),
        Err(SfuError::InvalidInput { .. })
    ));
    assert!(matches!(
        empty_room.validate(),
        Err(SfuError::InvalidInput { .. })
    ));
}

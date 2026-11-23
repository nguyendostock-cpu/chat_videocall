use jsonwebtoken::{Algorithm, EncodingKey, Header};
use uuid::Uuid;

use chat_common::security::Ed25519JwtCodec;

use super::{CallJoinTokenClaims, SfuError, SfuTokenVerifier};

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

#[test]
fn join_token_verifier_accepts_valid_eddsa_token_and_rejects_wrong_room_or_ttl() {
    // Arrange
    let now = 1_763_900_000_i64;
    let claims = CallJoinTokenClaims {
        room_id: "room-alpha".to_owned(),
        sub: Uuid::now_v7(),
        did: Uuid::now_v7(),
        can_publish: true,
        can_screen_share: false,
        iat: now,
        exp: now + 300,
        iss: "chat-gateway".to_owned(),
        aud: "chat-sfu".to_owned(),
    };
    let (token, pub_bytes) = sign_test_join_token([0x11_u8; 32], &claims);
    let verifier =
        SfuTokenVerifier::from_ed25519_public_bytes(&pub_bytes, "chat-gateway", "chat-sfu");

    // Act
    let ok = verifier.verify_join_token(&token, "room-alpha", now + 30);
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

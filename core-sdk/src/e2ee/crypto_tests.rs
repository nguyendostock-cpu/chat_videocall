//! Unit tests for Safe-Rust E2EE cryptographic primitives & Zero-PII redaction.

use zeroize::Zeroize as _;

use super::{
    AEAD_NONCE_LEN, Ed25519KeyPair, Redacted, SecretKey32, X25519KeyPair, aead_open, aead_seal,
    fill_random_array, hkdf_sha256_pair, verify_ed25519,
};
use crate::e2ee::error::E2eeError;

#[test]
fn secret_key_redacts_debug_and_display_and_zeroizes() {
    // Arrange
    let mut key = SecretKey32::from_bytes([0xAB_u8; 32]);
    let redacted_text = Redacted::new("top-secret-plaintext".to_owned());

    // Act
    let key_dbg = format!("{key:?}");
    let key_disp = format!("{key}");
    let text_dbg = format!("{redacted_text:?}");
    let text_disp = format!("{redacted_text}");
    key.zeroize();

    // Assert
    assert_eq!(key_dbg, "[REDACTED]");
    assert_eq!(key_disp, "[REDACTED]");
    assert_eq!(text_dbg, "[REDACTED]");
    assert_eq!(text_disp, "[REDACTED]");
    assert!(!text_dbg.contains("top-secret"));
    assert_eq!(key.as_bytes(), &[0_u8; 32]);
}

#[test]
fn x25519_dh_agreement_matches_and_rejects_low_order_point() {
    // Arrange
    let alice = X25519KeyPair::generate().unwrap();
    let bob = X25519KeyPair::generate().unwrap();
    let zero_point = [0_u8; 32];

    // Act
    let ab = alice.diffie_hellman(bob.public_bytes()).unwrap();
    let ba = bob.diffie_hellman(alice.public_bytes()).unwrap();
    let low_order = alice.diffie_hellman(&zero_point);

    // Assert
    assert_eq!(ab, ba);
    assert!(matches!(low_order, Err(E2eeError::InvalidPublicKey)));
    assert!(format!("{alice:?}").contains("[REDACTED]"));
}

#[test]
fn ed25519_sign_and_strict_verify_rejects_tampered_message() {
    // Arrange
    let pair = Ed25519KeyPair::generate().unwrap();
    let msg = b"signed-prekey-payload";

    // Act
    let sig = pair.sign(msg);
    let ok = verify_ed25519(pair.public_bytes(), msg, &sig);
    let bad = verify_ed25519(pair.public_bytes(), b"tampered-payload", &sig);

    // Assert
    assert!(ok.is_ok());
    assert!(matches!(bad, Err(E2eeError::InvalidPreKeySignature)));
    assert!(format!("{pair:?}").contains("[REDACTED]"));
}

#[test]
fn chacha20_poly1305_aead_roundtrip_and_aad_tamper_rejected() {
    // Arrange
    let key = SecretKey32::random().unwrap();
    let nonce: [u8; AEAD_NONCE_LEN] = fill_random_array().unwrap();
    let aad = b"header-metadata";
    let plaintext = b"Xin chao E2EE tieng Viet";

    // Act
    let ct = aead_seal(&key, &nonce, aad, plaintext).unwrap();
    let opened = aead_open(&key, &nonce, aad, &ct).unwrap();
    let bad_aad = aead_open(&key, &nonce, b"wrong-header", &ct);
    let mut tampered = ct.clone();
    tampered[0] ^= 0x01;
    let bad_ct = aead_open(&key, &nonce, aad, &tampered);

    // Assert
    assert_eq!(opened.expose().as_slice(), plaintext);
    assert!(bad_aad.is_err());
    assert!(bad_ct.is_err());
}

#[test]
fn hkdf_pair_derives_distinct_deterministic_keys() {
    // Arrange
    let salt = [0x11_u8; 32];
    let ikm = [0x22_u8; 32];

    // Act
    let (k1_a, k2_a) = hkdf_sha256_pair(&salt, &ikm, b"info").unwrap();
    let (k1_b, k2_b) = hkdf_sha256_pair(&salt, &ikm, b"info").unwrap();

    // Assert
    assert_eq!(k1_a, k1_b);
    assert_eq!(k2_a, k2_b);
    assert_ne!(k1_a, k2_a);
}

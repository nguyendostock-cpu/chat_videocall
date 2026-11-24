//! Unit tests for `E2eeCipherEnvelope` wire validation (`v = 1`, `<= 32 KiB`).

use super::{E2eeCipherEnvelope, E2eeCipherScheme, EnvelopeBuildInput};
use crate::e2ee::error::E2eeError;
use crate::e2ee::{E2EE_CIPHER_ENVELOPE_VERSION, MAX_E2EE_CIPHERTEXT_BYTES};

#[test]
fn envelope_roundtrip_preserves_fields_and_version_one() {
    // Arrange
    let env = E2eeCipherEnvelope::build(EnvelopeBuildInput {
        scheme: E2eeCipherScheme::DoubleRatchet,
        sender_device_id: "device-alice-1",
        key_gen: 1,
        ratchet_pub: Some(&[0x33_u8; 32]),
        counter: 7,
        prev_chain_len: 3,
        opk_id: None,
        nonce: [0x44_u8; 12],
        ciphertext: vec![0x55_u8; 32],
        x3dh: None,
        signature: None,
    });

    // Act
    let wire = env.encode_bytes().unwrap();
    let decoded = E2eeCipherEnvelope::decode_bytes(&wire).unwrap();

    // Assert
    assert_eq!(decoded.v, E2EE_CIPHER_ENVELOPE_VERSION);
    assert_eq!(decoded, env);
    assert!(wire.len() <= MAX_E2EE_CIPHERTEXT_BYTES);
}

#[test]
fn envelope_rejects_oversized_payload_above_32_kib() {
    // Arrange
    let env = E2eeCipherEnvelope::build(EnvelopeBuildInput {
        scheme: E2eeCipherScheme::DoubleRatchet,
        sender_device_id: "device-alice-1",
        key_gen: 1,
        ratchet_pub: Some(&[0x11_u8; 32]),
        counter: 0,
        prev_chain_len: 0,
        opk_id: None,
        nonce: [0x22_u8; 12],
        ciphertext: vec![0xAA_u8; 26_000],
        x3dh: None,
        signature: None,
    });

    // Act
    let encoded = env.encode_bytes();
    let raw_oversized = vec![b'a'; MAX_E2EE_CIPHERTEXT_BYTES + 1];
    let decoded = E2eeCipherEnvelope::decode_bytes(&raw_oversized);

    // Assert
    assert!(matches!(encoded, Err(E2eeError::EnvelopeTooLarge { .. })));
    assert!(matches!(decoded, Err(E2eeError::EnvelopeTooLarge { .. })));
}

#[test]
fn envelope_rejects_unsupported_version_and_missing_sender_signature() {
    // Arrange
    let mut bad_ver = E2eeCipherEnvelope::build(EnvelopeBuildInput {
        scheme: E2eeCipherScheme::DoubleRatchet,
        sender_device_id: "device-1",
        key_gen: 1,
        ratchet_pub: Some(&[0x01_u8; 32]),
        counter: 0,
        prev_chain_len: 0,
        opk_id: None,
        nonce: [0x02_u8; 12],
        ciphertext: vec![0x03_u8; 24],
        x3dh: None,
        signature: None,
    });
    bad_ver.v = 2;

    let missing_sig = E2eeCipherEnvelope::build(EnvelopeBuildInput {
        scheme: E2eeCipherScheme::SenderKey,
        sender_device_id: "device-1",
        key_gen: 1,
        ratchet_pub: None,
        counter: 0,
        prev_chain_len: 0,
        opk_id: None,
        nonce: [0x02_u8; 12],
        ciphertext: vec![0x03_u8; 24],
        x3dh: None,
        signature: None,
    });

    // Act & Assert
    assert!(matches!(
        bad_ver.validate(),
        Err(E2eeError::UnsupportedEnvelopeVersion(2))
    ));
    assert!(matches!(
        missing_sig.validate(),
        Err(E2eeError::InvalidEnvelope(_))
    ));
}

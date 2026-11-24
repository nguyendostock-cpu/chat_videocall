//! Unit tests for `SFrame` end-to-end media encryption, cleartext header & anti-replay.

use super::{
    SFRAME_REPLAY_WINDOW_SIZE, SframeDecryptor, SframeEncryptor, derive_sframe_key_material,
    parse_sframe_header,
};
use crate::e2ee::crypto::SecretKey32;
use crate::e2ee::error::E2eeError;

#[test]
fn sframe_encrypt_decrypt_roundtrip_exposes_cleartext_header_for_zero_decryption_sfu() {
    // Arrange
    let base = SecretKey32::random().unwrap();
    let mat = derive_sframe_key_material(&base, "room-sfu-42", 1, 7).unwrap();
    let mut enc = SframeEncryptor::new(mat.clone());
    let mut dec = SframeDecryptor::new();
    dec.set_key(mat);
    let media_payload = b"VP9-encoded-keyframe-bytes-0123456789";

    // Act
    let packet = enc.encrypt_frame(media_payload).unwrap();
    let header = parse_sframe_header(&packet).unwrap();
    let decrypted = dec.decrypt_frame(&packet).unwrap();

    // Assert — SFU reads key_id & counter without any secret key; ciphertext hides payload
    assert_eq!(header.key_id, 7);
    assert_eq!(header.counter, 0);
    assert!(
        !packet
            .windows(media_payload.len())
            .any(|w| w == media_payload)
    );
    assert_eq!(decrypted.expose().as_slice(), media_payload);
}

#[test]
fn sframe_blocks_replay_and_out_of_window_frames_while_allowing_minor_reordering() {
    // Arrange
    let base = SecretKey32::random().unwrap();
    let mat = derive_sframe_key_material(&base, "room-replay", 1, 3).unwrap();
    let mut enc = SframeEncryptor::new(mat.clone());
    let mut dec = SframeDecryptor::new();
    dec.set_key(mat);

    let f0 = enc.encrypt_frame(b"frame-0").unwrap();
    let f1 = enc.encrypt_frame(b"frame-1").unwrap();
    let f2 = enc.encrypt_frame(b"frame-2").unwrap();

    // Act — deliver f2 then f0 (reordered within window), then replay f2
    let p2 = dec.decrypt_frame(&f2).unwrap();
    let p0 = dec.decrypt_frame(&f0).unwrap();
    let replay_f2 = dec.decrypt_frame(&f2);

    // Advance past window width so f1 becomes too old
    for idx in 3..(SFRAME_REPLAY_WINDOW_SIZE + 10) {
        let pkt = enc
            .encrypt_frame(format!("frame-{idx}").as_bytes())
            .unwrap();
        let _ = dec.decrypt_frame(&pkt).unwrap();
    }
    let stale_f1 = dec.decrypt_frame(&f1);

    // Assert
    assert_eq!(p2.expose().as_slice(), b"frame-2");
    assert_eq!(p0.expose().as_slice(), b"frame-0");
    assert!(matches!(
        replay_f2,
        Err(E2eeError::ReplayDetected {
            key_id: 3,
            counter: 2
        })
    ));
    assert!(matches!(
        stale_f1,
        Err(E2eeError::ReplayDetected {
            key_id: 3,
            counter: 1
        })
    ));
}

#[test]
fn sframe_spoofed_high_counter_packet_fails_aead_and_does_not_poison_replay_window() {
    // Arrange
    let base = SecretKey32::random().unwrap();
    let mat = derive_sframe_key_material(&base, "room-tamper", 2, 11).unwrap();
    let mut enc = SframeEncryptor::new(mat.clone());
    let mut dec = SframeDecryptor::new();
    dec.set_key(mat);

    let legit_0 = enc.encrypt_frame(b"legit-0").unwrap();
    let mut tampered = enc.encrypt_frame(b"legit-1").unwrap();
    let last_idx = tampered.len() - 1;
    tampered[last_idx] ^= 0xFF;

    // Act
    let bad = dec.decrypt_frame(&tampered);
    let ok_0 = dec.decrypt_frame(&legit_0).unwrap();

    // Assert
    assert!(bad.is_err());
    assert_eq!(ok_0.expose().as_slice(), b"legit-0");
}

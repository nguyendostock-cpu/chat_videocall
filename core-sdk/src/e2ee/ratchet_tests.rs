//! Unit tests for Double Ratchet 1-1 encryption, out-of-order skipped keys & `DecryptionDesync`.

use super::{
    DoubleRatchetSession, MAX_SKIP_MESSAGE_KEYS, RatchetSessionMeta, RatchetSessionState,
    decrypt_ratchet_utf8,
};
use crate::e2ee::error::{DesyncReason, E2EE_STATE_DECRYPTION_DESYNC, MessageDecryptOutcome};
use crate::e2ee::x3dh::{DeviceKeyStore, x3dh_initiate, x3dh_respond};

fn establish_pair() -> (DoubleRatchetSession, DoubleRatchetSession) {
    let alice_keys = DeviceKeyStore::generate("alice-dev", 4).unwrap();
    let mut bob_keys = DeviceKeyStore::generate("bob-dev", 4).unwrap();
    let bob_bundle = bob_keys.export_prekey_bundle(true);

    let init = x3dh_initiate(&alice_keys, &bob_bundle).unwrap();
    let resp = x3dh_respond(&mut bob_keys, &init.wire_metadata, init.used_opk_id).unwrap();

    let alice_session = DoubleRatchetSession::init_initiator(
        RatchetSessionMeta {
            session_id: "sess-1".to_owned(),
            conversation_id: "conv-1".to_owned(),
            local_device_id: "alice-dev".to_owned(),
            peer_user_id: "bob".to_owned(),
            peer_device_id: "bob-dev".to_owned(),
        },
        init,
    )
    .unwrap();
    let bob_session = DoubleRatchetSession::init_responder(
        RatchetSessionMeta {
            session_id: "sess-1".to_owned(),
            conversation_id: "conv-1".to_owned(),
            local_device_id: "bob-dev".to_owned(),
            peer_user_id: "alice".to_owned(),
            peer_device_id: "alice-dev".to_owned(),
        },
        resp,
    );
    (alice_session, bob_session)
}

#[test]
fn double_ratchet_ping_pong_and_out_of_order_delivery_succeeds() {
    // Arrange
    let (mut alice, mut bob) = establish_pair();

    // Act — Alice sends 3 messages; Bob receives #2, then #0, then #1 (out of order)
    let m0 = alice.encrypt(b"tin-0").unwrap();
    let m1 = alice.encrypt(b"tin-1").unwrap();
    let m2 = alice.encrypt(b"tin-2").unwrap();

    let p2 = decrypt_ratchet_utf8(&mut bob, &m2).unwrap();
    assert_eq!(bob.skipped_keys_count(), 2);
    let p0 = decrypt_ratchet_utf8(&mut bob, &m0).unwrap();
    let p1 = decrypt_ratchet_utf8(&mut bob, &m1).unwrap();

    // Act — Bob replies, triggering DH ratchet step, then Alice replies
    let reply = bob.encrypt(b"chao-alice").unwrap();
    let r_plain = decrypt_ratchet_utf8(&mut alice, &reply).unwrap();
    let followup = alice.encrypt(b"ratchet-step-2").unwrap();
    let f_plain = decrypt_ratchet_utf8(&mut bob, &followup).unwrap();

    // Assert
    assert_eq!(p0.expose(), "tin-0");
    assert_eq!(p1.expose(), "tin-1");
    assert_eq!(p2.expose(), "tin-2");
    assert_eq!(bob.skipped_keys_count(), 0);
    assert_eq!(r_plain.expose(), "chao-alice");
    assert_eq!(f_plain.expose(), "ratchet-step-2");
}

#[test]
fn double_ratchet_tampered_ciphertext_returns_structured_desync_never_garbage() {
    // Arrange
    let (mut alice, mut bob) = establish_pair();
    let mut env = alice.encrypt(b"secret message").unwrap();
    let mut raw_ct = env.ciphertext_bytes().unwrap();
    raw_ct[0] ^= 0xFF;
    env.ct_b64 = crate::e2ee::crypto::encode_b64(&raw_ct);

    // Act
    let outcome = bob.decrypt(&env);
    let desync = outcome
        .into_utf8_text("conv-1", "alice", "alice-dev")
        .unwrap_err();

    // Assert
    assert!(desync.rekey_needed);
    assert_eq!(desync.reason, DesyncReason::AeadAuthenticationFailed);
    assert_eq!(desync.placeholder_state, E2EE_STATE_DECRYPTION_DESYNC);
    assert_eq!(bob.state(), RatchetSessionState::Desynced);
}

#[test]
fn double_ratchet_rejects_excessive_counter_jump_anti_dos_cap() {
    // Arrange
    let (mut alice, mut bob) = establish_pair();
    let mut forged = alice.encrypt(b"msg").unwrap();
    forged.counter = 500;

    // Act
    let outcome = bob.decrypt(&forged);

    // Assert
    assert!(bob.skipped_keys_count() <= MAX_SKIP_MESSAGE_KEYS);
    assert!(matches!(
        outcome,
        MessageDecryptOutcome::Desync(d)
            if d.rekey_needed && d.reason == DesyncReason::CounterOutOfWindow
    ));
}

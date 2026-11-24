//! Unit tests for Group `Sender Keys`, out-of-order decryption & rotation on member kick.

use super::{GroupSenderKeyStore, SenderKeyDistribution};
use crate::e2ee::error::{DesyncReason, MessageDecryptOutcome};

#[test]
fn sender_keys_group_encrypt_decrypt_and_out_of_order_delivery() {
    // Arrange
    let mut alice = GroupSenderKeyStore::new();
    let mut bob = GroupSenderKeyStore::new();
    let dist = alice
        .create_own_sender_key("grp-1", "alice", "alice-dev")
        .unwrap();
    let wire = dist.to_bytes().unwrap();
    bob.import_distribution(&SenderKeyDistribution::from_bytes(&wire).unwrap())
        .unwrap();

    // Act — Alice sends 3 messages, Bob decrypts #2 then #0 then #1
    let m0 = alice.encrypt_group_message("grp-1", b"nhom-0").unwrap();
    let m1 = alice.encrypt_group_message("grp-1", b"nhom-1").unwrap();
    let m2 = alice.encrypt_group_message("grp-1", b"nhom-2").unwrap();

    let o2 = bob.decrypt_group_message("grp-1", "alice", &m2);
    let o0 = bob.decrypt_group_message("grp-1", "alice", &m0);
    let o1 = bob.decrypt_group_message("grp-1", "alice", &m1);

    // Assert
    assert!(matches!(o0, MessageDecryptOutcome::Decrypted(p) if p.expose() == b"nhom-0"));
    assert!(matches!(o1, MessageDecryptOutcome::Decrypted(p) if p.expose() == b"nhom-1"));
    assert!(matches!(o2, MessageDecryptOutcome::Decrypted(p) if p.expose() == b"nhom-2"));
    assert!(format!("{dist:?}").contains("[REDACTED]"));
}

#[test]
fn sender_keys_rotation_on_kick_prevents_removed_member_from_decrypting() {
    // Arrange
    let mut alice = GroupSenderKeyStore::new();
    let mut bob = GroupSenderKeyStore::new();
    let mut mallory = GroupSenderKeyStore::new();

    let gen1 = alice
        .create_own_sender_key("grp-sec", "alice", "alice-dev")
        .unwrap();
    bob.import_distribution(&gen1).unwrap();
    mallory.import_distribution(&gen1).unwrap();

    let before_kick = alice.encrypt_group_message("grp-sec", b"before").unwrap();
    assert!(matches!(
        mallory.decrypt_group_message("grp-sec", "alice", &before_kick),
        MessageDecryptOutcome::Decrypted(_)
    ));

    // Act — Mallory is kicked; Alice rotates key & distributes gen2 only to Bob
    let gen2 = alice
        .rotate_on_membership_change("grp-sec", "alice", "alice-dev", Some("mallory"))
        .unwrap();
    bob.import_distribution(&gen2).unwrap();
    let after_kick = alice
        .encrypt_group_message("grp-sec", b"after-kick")
        .unwrap();

    let bob_res = bob.decrypt_group_message("grp-sec", "alice", &after_kick);
    let mallory_res = mallory.decrypt_group_message("grp-sec", "alice", &after_kick);

    // Assert
    assert_eq!(alice.own_generation_and_epoch("grp-sec"), Some((2, 2)));
    assert!(matches!(bob_res, MessageDecryptOutcome::Decrypted(p) if p.expose() == b"after-kick"));
    assert!(matches!(
        mallory_res,
        MessageDecryptOutcome::Desync(d) if d.rekey_needed && d.reason == DesyncReason::SenderKeyMissing
    ));
}

#[test]
fn sender_keys_forged_signature_rejected_without_advancing_chain() {
    // Arrange
    let mut alice = GroupSenderKeyStore::new();
    let mut bob = GroupSenderKeyStore::new();
    let dist = alice
        .create_own_sender_key("grp-2", "alice", "alice-dev")
        .unwrap();
    bob.import_distribution(&dist).unwrap();

    let valid = alice.encrypt_group_message("grp-2", b"authentic").unwrap();
    let mut forged = valid.clone();
    let mut sig = forged.signature_bytes().unwrap();
    sig[0] ^= 0xAA;
    forged.sig_b64 = Some(crate::e2ee::crypto::encode_b64(&sig));

    // Act
    let forged_res = bob.decrypt_group_message("grp-2", "alice", &forged);
    let valid_res = bob.decrypt_group_message("grp-2", "alice", &valid);

    // Assert — forged packet rejected & valid counter 0 still decrypts cleanly
    assert!(matches!(
        forged_res,
        MessageDecryptOutcome::Desync(d) if d.reason == DesyncReason::InvalidSignature
    ));
    assert!(matches!(valid_res, MessageDecryptOutcome::Decrypted(p) if p.expose() == b"authentic"));
}

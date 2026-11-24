//! Unit tests for 60-digit symmetric Safety Number & Key-Change detection (`US-033` AC#1, AC#3).

use super::{
    IdentityDescriptor, IdentityTrustStore, PeerIdentityTrustStatus, compute_safety_number,
};
use crate::e2ee::SAFETY_NUMBER_DIGITS;
use crate::e2ee::error::E2eeError;
use crate::e2ee::x3dh::IdentityKeyPair;

#[test]
fn safety_number_is_60_digits_12_groups_and_symmetric_between_peers() {
    // Arrange
    let alice = IdentityKeyPair::generate().unwrap();
    let bob = IdentityKeyPair::generate().unwrap();
    let alice_desc = IdentityDescriptor {
        user_id: "user-alice",
        identity_sign_pub: alice.signing_public_bytes(),
        identity_dh_pub: alice.dh_public_bytes(),
    };
    let bob_desc = IdentityDescriptor {
        user_id: "user-bob",
        identity_sign_pub: bob.signing_public_bytes(),
        identity_dh_pub: bob.dh_public_bytes(),
    };

    // Act
    let sn_ab = compute_safety_number(&alice_desc, &bob_desc);
    let sn_ba = compute_safety_number(&bob_desc, &alice_desc);
    let groups: Vec<&str> = sn_ab.numeric_60_digits.split(' ').collect();

    // Assert
    assert_eq!(sn_ab, sn_ba);
    assert_eq!(groups.len(), 12);
    assert!(
        groups
            .iter()
            .all(|g| g.len() == 5 && g.chars().all(|c| c.is_ascii_digit()))
    );
    assert_eq!(sn_ab.compact_digits().len(), SAFETY_NUMBER_DIGITS);
    assert_eq!(sn_ab.fingerprint_hex.len(), 64);
}

#[test]
fn trust_store_detects_key_change_blocks_until_acked_and_supports_verification() {
    // Arrange
    let alice = IdentityKeyPair::generate().unwrap();
    let bob_v1 = IdentityKeyPair::generate().unwrap();
    let bob_v2 = IdentityKeyPair::generate().unwrap();
    let mut store = IdentityTrustStore::new(
        "user-alice",
        *alice.signing_public_bytes(),
        *alice.dh_public_bytes(),
    );

    // Act — initial TOFU registration
    let first = store.observe_peer_identity(
        "user-bob",
        "bob-dev-1",
        *bob_v1.signing_public_bytes(),
        *bob_v1.dh_public_bytes(),
        1_000,
    );
    let fp_v1 = store
        .get_peer("user-bob", "bob-dev-1")
        .unwrap()
        .safety_number
        .fingerprint_hex
        .clone();
    store
        .mark_verified("user-bob", "bob-dev-1", &fp_v1, 1_100)
        .unwrap();

    // Act — Bob reinstalls app, identity key changes
    let change = store
        .observe_peer_identity(
            "user-bob",
            "bob-dev-1",
            *bob_v2.signing_public_bytes(),
            *bob_v2.dh_public_bytes(),
            2_000,
        )
        .expect("must emit KeyChangeEvent");
    let blocked = store.ensure_trusted("user-bob", "bob-dev-1");
    let bad_verify = store.mark_verified("user-bob", "bob-dev-1", &fp_v1, 2_100);

    // Act — user acknowledges key change
    store
        .acknowledge_key_change("user-bob", "bob-dev-1")
        .unwrap();
    let trusted_after_ack = store.ensure_trusted("user-bob", "bob-dev-1");

    // Assert
    assert!(first.is_none());
    assert_eq!(change.previous_key_version, 1);
    assert_eq!(change.new_key_version, 2);
    assert_ne!(change.previous_fingerprint_hex, change.new_fingerprint_hex);
    assert!(matches!(
        blocked,
        Err(E2eeError::KeyChangeUnacknowledged { .. })
    ));
    assert!(matches!(bad_verify, Err(E2eeError::FingerprintMismatch)));
    assert!(trusted_after_ack.is_ok());
    assert_eq!(
        store
            .get_peer("user-bob", "bob-dev-1")
            .unwrap()
            .trust_status,
        PeerIdentityTrustStatus::Tofu
    );
}

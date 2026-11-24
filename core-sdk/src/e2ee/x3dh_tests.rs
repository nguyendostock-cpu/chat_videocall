//! Unit tests for `X3DH` key generation, Signed `PreKey` verification & 3-DH/4-DH agreement.

use super::{DeviceKeyStore, MAX_ONE_TIME_PREKEYS, x3dh_initiate, x3dh_respond};
use crate::e2ee::error::E2eeError;

#[test]
fn x3dh_4dh_with_opk_derives_matching_secret_and_consumes_opk() {
    // Arrange
    let alice = DeviceKeyStore::generate("alice-dev-1", 5).unwrap();
    let mut bob = DeviceKeyStore::generate("bob-dev-1", 3).unwrap();
    let bob_bundle = bob.export_prekey_bundle(true);

    // Act
    let init = x3dh_initiate(&alice, &bob_bundle).unwrap();
    let resp = x3dh_respond(&mut bob, &init.wire_metadata, init.used_opk_id).unwrap();
    let replay = x3dh_respond(&mut bob, &init.wire_metadata, init.used_opk_id);

    // Assert
    assert_eq!(init.shared_secret, resp.shared_secret);
    assert_eq!(init.associated_data, resp.associated_data);
    assert_eq!(bob.available_one_time_prekeys(), 2);
    assert!(matches!(replay, Err(E2eeError::PreKeyNotFound(_))));
    assert!(format!("{init:?}").contains("[REDACTED]"));
}

#[test]
fn x3dh_3dh_fallback_without_opk_derives_matching_secret() {
    // Arrange
    let alice = DeviceKeyStore::generate("alice-dev-1", 0).unwrap();
    let mut bob = DeviceKeyStore::generate("bob-dev-1", 0).unwrap();
    let bob_bundle = bob.export_prekey_bundle(true);

    // Act
    let init = x3dh_initiate(&alice, &bob_bundle).unwrap();
    let resp = x3dh_respond(&mut bob, &init.wire_metadata, init.used_opk_id).unwrap();

    // Assert
    assert!(init.used_opk_id.is_none());
    assert_eq!(init.shared_secret, resp.shared_secret);
    assert_eq!(init.associated_data, resp.associated_data);
}

#[test]
fn x3dh_rejects_forged_signed_prekey_signature_before_dh() {
    // Arrange
    let alice = DeviceKeyStore::generate("alice-dev-1", 1).unwrap();
    let bob = DeviceKeyStore::generate("bob-dev-1", 1).unwrap();
    let mut forged_bundle = bob.export_prekey_bundle(true);
    forged_bundle.signed_prekey.signature[0] ^= 0xFF;

    // Act
    let result = x3dh_initiate(&alice, &forged_bundle);

    // Assert
    assert!(matches!(result, Err(E2eeError::InvalidPreKeySignature)));
}

#[test]
fn device_key_store_enforces_200_opk_cap_and_rotates_spk() {
    // Arrange
    let mut store = DeviceKeyStore::generate("dev-cap", 190).unwrap();

    // Act
    let over_cap = store.replenish_one_time_prekeys(11);
    let exact_cap = store.replenish_one_time_prekeys(10).unwrap();
    let new_spk = store.rotate_signed_prekey().unwrap();

    // Assert
    assert!(matches!(
        over_cap,
        Err(E2eeError::OneTimePreKeyLimitExceeded {
            count: 201,
            max: MAX_ONE_TIME_PREKEYS
        })
    ));
    assert_eq!(exact_cap.len(), 10);
    assert_eq!(store.available_one_time_prekeys(), MAX_ONE_TIME_PREKEYS);
    assert_eq!(new_spk.key_id, 2);
    assert!(store.export_prekey_bundle(false).verify_signature().is_ok());
}

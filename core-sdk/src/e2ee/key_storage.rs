//! Persistent JSON serialization for [`DeviceKeyStore`] stored inside `SecretStore`
//! so a device's E2EE identity keys survive app restarts (`BLK-G3-P4-01`, `US-033`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize as _;

use super::crypto::{Ed25519KeyPair, SecretKey32, X25519KeyPair, decode_b64_fixed, encode_b64};
use super::error::E2eeError;
use super::prekeys::{
    DeviceKeyStore, IdentityKeyPair, MAX_ONE_TIME_PREKEYS, OneTimePreKeyPair, SignedPreKeyPair,
};

const DEVICE_KEY_STORE_SCHEMA_V1: u32 = 1;

#[derive(Serialize, Deserialize)]
struct PersistedOneTimePreKey {
    key_id: u32,
    secret_b64: String,
}

impl Drop for PersistedOneTimePreKey {
    fn drop(&mut self) {
        self.secret_b64.zeroize();
    }
}

#[derive(Serialize, Deserialize)]
struct PersistedDeviceKeyStore {
    v: u32,
    device_id: String,
    registration_id: u32,
    key_version: u32,
    identity_sign_secret_b64: String,
    identity_dh_secret_b64: String,
    spk_key_id: u32,
    spk_secret_b64: String,
    spk_signature_b64: String,
    one_time_prekeys: Vec<PersistedOneTimePreKey>,
    next_spk_id: u32,
    next_opk_id: u32,
}

impl Drop for PersistedDeviceKeyStore {
    fn drop(&mut self) {
        self.identity_sign_secret_b64.zeroize();
        self.identity_dh_secret_b64.zeroize();
        self.spk_secret_b64.zeroize();
    }
}

impl DeviceKeyStore {
    /// Serializes the device's full E2EE key material to JSON for storage in `SecretStore`.
    pub fn to_secret_json(&self) -> Result<String, E2eeError> {
        let one_time_prekeys = self
            .one_time_prekey_pairs()
            .map(|pair| PersistedOneTimePreKey {
                key_id: pair.key_id,
                secret_b64: encode_b64(pair.key_pair.secret().as_bytes()),
            })
            .collect();
        let persisted = PersistedDeviceKeyStore {
            v: DEVICE_KEY_STORE_SCHEMA_V1,
            device_id: self.device_id().to_owned(),
            registration_id: self.identity().registration_id(),
            key_version: self.identity().key_version(),
            identity_sign_secret_b64: encode_b64(self.identity().signing_secret_bytes()),
            identity_dh_secret_b64: encode_b64(self.identity().dh_secret_bytes()),
            spk_key_id: self.signed_prekey().key_id,
            spk_secret_b64: encode_b64(self.signed_prekey().key_pair.secret().as_bytes()),
            spk_signature_b64: encode_b64(&self.signed_prekey().signature),
            one_time_prekeys,
            next_spk_id: self.next_spk_id(),
            next_opk_id: self.next_opk_id(),
        };
        serde_json::to_string(&persisted)
            .map_err(|_| E2eeError::InvalidEnvelope("device key store serialize failed"))
    }

    /// Restores a previously persisted [`DeviceKeyStore`] from `SecretStore` JSON.
    pub fn from_secret_json(raw: &str) -> Result<Self, E2eeError> {
        let persisted: PersistedDeviceKeyStore = serde_json::from_str(raw)
            .map_err(|_| E2eeError::InvalidEnvelope("device key store json invalid"))?;
        if persisted.v != DEVICE_KEY_STORE_SCHEMA_V1
            || persisted.device_id.trim().is_empty()
            || persisted.registration_id == 0
        {
            return Err(E2eeError::InvalidEnvelope(
                "device key store metadata invalid",
            ));
        }
        if persisted.one_time_prekeys.len() > MAX_ONE_TIME_PREKEYS {
            return Err(E2eeError::OneTimePreKeyLimitExceeded {
                count: persisted.one_time_prekeys.len(),
                max: MAX_ONE_TIME_PREKEYS,
            });
        }

        let sign_seed =
            SecretKey32::from_bytes(decode_b64_fixed::<32>(&persisted.identity_sign_secret_b64)?);
        let dh_seed =
            SecretKey32::from_bytes(decode_b64_fixed::<32>(&persisted.identity_dh_secret_b64)?);
        let identity = IdentityKeyPair::from_persisted_parts(
            Ed25519KeyPair::from_secret(sign_seed),
            X25519KeyPair::from_secret(dh_seed),
            persisted.registration_id,
            persisted.key_version.max(1),
        );

        let spk_seed = SecretKey32::from_bytes(decode_b64_fixed::<32>(&persisted.spk_secret_b64)?);
        let spk_sig = decode_b64_fixed::<64>(&persisted.spk_signature_b64)?;
        let signed_prekey = SignedPreKeyPair {
            key_id: persisted.spk_key_id.max(1),
            key_pair: X25519KeyPair::from_secret(spk_seed),
            signature: spk_sig,
        };

        let mut opks = BTreeMap::new();
        for item in &persisted.one_time_prekeys {
            let opk_seed = SecretKey32::from_bytes(decode_b64_fixed::<32>(&item.secret_b64)?);
            opks.insert(
                item.key_id,
                OneTimePreKeyPair {
                    key_id: item.key_id,
                    key_pair: X25519KeyPair::from_secret(opk_seed),
                },
            );
        }

        let restored = Self::from_persisted_parts(
            persisted.device_id.clone(),
            identity,
            signed_prekey,
            opks,
            persisted
                .next_spk_id
                .max(persisted.spk_key_id.saturating_add(1)),
            persisted.next_opk_id.max(1),
        );
        restored.export_prekey_bundle(false).verify_signature()?;
        Ok(restored)
    }
}

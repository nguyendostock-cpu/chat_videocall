//! Device Identity Key, Signed `PreKey`, One-Time `PreKeys` & `DeviceKeyStore` (`api-design.md` §3.2 G).

use std::collections::BTreeMap;

use super::crypto::{
    Ed25519KeyPair, SecretKey32, X25519KeyPair, random_nonzero_u32, verify_ed25519,
};
use super::error::E2eeError;

/// Maximum unconsumed One-Time `PreKeys` held per device (`api-design.md` §3.2 G).
pub const MAX_ONE_TIME_PREKEYS: usize = 200;

const SPK_SIGNATURE_DOMAIN: &[u8] = b"chat-e2ee-v1-signed-prekey";

/// Long-term device identity key material (`Ed25519` signing + `X25519` DH).
#[derive(Debug, Clone)]
pub struct IdentityKeyPair {
    signing: Ed25519KeyPair,
    dh: X25519KeyPair,
    registration_id: u32,
    key_version: u32,
}

impl IdentityKeyPair {
    /// Generates a new device identity key pair from `ring::rand::SystemRandom`.
    pub fn generate() -> Result<Self, E2eeError> {
        Ok(Self {
            signing: Ed25519KeyPair::generate()?,
            dh: X25519KeyPair::generate()?,
            registration_id: random_nonzero_u32()?,
            key_version: 1,
        })
    }

    /// Returns the 32-byte Ed25519 verifying key.
    #[must_use]
    pub const fn signing_public_bytes(&self) -> &[u8; 32] {
        self.signing.public_bytes()
    }

    /// Returns the 32-byte X25519 identity public key.
    #[must_use]
    pub const fn dh_public_bytes(&self) -> &[u8; 32] {
        self.dh.public_bytes()
    }

    /// Returns the non-zero device registration identifier.
    #[must_use]
    pub const fn registration_id(&self) -> u32 {
        self.registration_id
    }

    /// Returns the monotonic identity key version (`>= 1`).
    #[must_use]
    pub const fn key_version(&self) -> u32 {
        self.key_version
    }

    /// Signs a Signed `PreKey` public key with domain separation.
    #[must_use]
    pub fn sign_prekey(&self, key_id: u32, spk_public: &[u8; 32]) -> [u8; 64] {
        let msg = build_spk_signature_payload(key_id, spk_public);
        self.signing.sign(&msg)
    }

    /// Computes X25519 DH using the identity DH secret scalar.
    pub fn diffie_hellman(&self, peer_public: &[u8; 32]) -> Result<SecretKey32, E2eeError> {
        self.dh.diffie_hellman(peer_public)
    }

    pub(super) const fn signing_secret_bytes(&self) -> &[u8; 32] {
        self.signing.secret().as_bytes()
    }

    pub(super) const fn dh_secret_bytes(&self) -> &[u8; 32] {
        self.dh.secret().as_bytes()
    }

    pub(super) const fn from_persisted_parts(
        signing: Ed25519KeyPair,
        dh: X25519KeyPair,
        registration_id: u32,
        key_version: u32,
    ) -> Self {
        Self {
            signing,
            dh,
            registration_id,
            key_version,
        }
    }
}

/// Public view of a Signed `PreKey` published to the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedPreKeyPublic {
    pub key_id: u32,
    pub public_key: [u8; 32],
    pub signature: [u8; 64],
}

/// Local Signed `PreKey` pair (private X25519 scalar + Ed25519 signature).
#[derive(Debug, Clone)]
pub struct SignedPreKeyPair {
    pub key_id: u32,
    pub key_pair: X25519KeyPair,
    pub signature: [u8; 64],
}

impl SignedPreKeyPair {
    /// Exports the public portion safe for server upload.
    #[must_use]
    pub fn public_record(&self) -> SignedPreKeyPublic {
        SignedPreKeyPublic {
            key_id: self.key_id,
            public_key: *self.key_pair.public_bytes(),
            signature: self.signature,
        }
    }
}

/// Public view of a single-use One-Time `PreKey`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneTimePreKeyPublic {
    pub key_id: u32,
    pub public_key: [u8; 32],
}

/// Local single-use One-Time `PreKey` pair.
#[derive(Debug, Clone)]
pub struct OneTimePreKeyPair {
    pub key_id: u32,
    pub key_pair: X25519KeyPair,
}

impl OneTimePreKeyPair {
    /// Exports the public portion safe for server upload.
    #[must_use]
    pub fn public_record(&self) -> OneTimePreKeyPublic {
        OneTimePreKeyPublic {
            key_id: self.key_id,
            public_key: *self.key_pair.public_bytes(),
        }
    }
}

/// Remote device `PreKey` bundle fetched from `GET /api/v1/e2ee/users/{user_id}/prekey-bundle`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreKeyBundle {
    pub device_id: String,
    pub registration_id: u32,
    pub identity_sign_pub: [u8; 32],
    pub identity_dh_pub: [u8; 32],
    pub identity_key_version: u32,
    pub signed_prekey: SignedPreKeyPublic,
    pub one_time_prekey: Option<OneTimePreKeyPublic>,
}

impl PreKeyBundle {
    /// Verifies the Ed25519 signature on `signed_prekey` BEFORE trusting the bundle.
    pub fn verify_signature(&self) -> Result<(), E2eeError> {
        let payload =
            build_spk_signature_payload(self.signed_prekey.key_id, &self.signed_prekey.public_key);
        verify_ed25519(
            &self.identity_sign_pub,
            &payload,
            &self.signed_prekey.signature,
        )
    }
}

/// Local E2EE device key store owning Identity Key, Signed `PreKey`, and bounded One-Time `PreKeys`.
#[derive(Debug, Clone)]
pub struct DeviceKeyStore {
    device_id: String,
    identity: IdentityKeyPair,
    signed_prekey: SignedPreKeyPair,
    one_time_prekeys: BTreeMap<u32, OneTimePreKeyPair>,
    next_spk_id: u32,
    next_opk_id: u32,
}

impl DeviceKeyStore {
    /// Generates a complete device key store with `opk_count` One-Time `PreKeys` (`<= 200`).
    pub fn generate(device_id: impl Into<String>, opk_count: usize) -> Result<Self, E2eeError> {
        if opk_count > MAX_ONE_TIME_PREKEYS {
            return Err(E2eeError::OneTimePreKeyLimitExceeded {
                count: opk_count,
                max: MAX_ONE_TIME_PREKEYS,
            });
        }
        let identity = IdentityKeyPair::generate()?;
        let spk_pair = X25519KeyPair::generate()?;
        let signature = identity.sign_prekey(1, spk_pair.public_bytes());
        let signed_prekey = SignedPreKeyPair {
            key_id: 1,
            key_pair: spk_pair,
            signature,
        };
        let mut store = Self {
            device_id: device_id.into(),
            identity,
            signed_prekey,
            one_time_prekeys: BTreeMap::new(),
            next_spk_id: 2,
            next_opk_id: 1,
        };
        store.replenish_one_time_prekeys(opk_count)?;
        Ok(store)
    }

    /// Generates `count` additional One-Time `PreKeys` up to [`MAX_ONE_TIME_PREKEYS`].
    pub fn replenish_one_time_prekeys(
        &mut self,
        count: usize,
    ) -> Result<Vec<OneTimePreKeyPublic>, E2eeError> {
        let total = self.one_time_prekeys.len().saturating_add(count);
        if total > MAX_ONE_TIME_PREKEYS {
            return Err(E2eeError::OneTimePreKeyLimitExceeded {
                count: total,
                max: MAX_ONE_TIME_PREKEYS,
            });
        }
        let mut generated = Vec::with_capacity(count);
        for _ in 0..count {
            let key_id = self.next_opk_id;
            self.next_opk_id = self.next_opk_id.saturating_add(1);
            let pair = OneTimePreKeyPair {
                key_id,
                key_pair: X25519KeyPair::generate()?,
            };
            generated.push(pair.public_record());
            self.one_time_prekeys.insert(key_id, pair);
        }
        Ok(generated)
    }

    /// Rotates the Signed `PreKey` and signs the new public key with the Identity Key.
    pub fn rotate_signed_prekey(&mut self) -> Result<SignedPreKeyPublic, E2eeError> {
        let key_id = self.next_spk_id;
        self.next_spk_id = self.next_spk_id.saturating_add(1);
        let key_pair = X25519KeyPair::generate()?;
        let signature = self.identity.sign_prekey(key_id, key_pair.public_bytes());
        self.signed_prekey = SignedPreKeyPair {
            key_id,
            key_pair,
            signature,
        };
        Ok(self.signed_prekey.public_record())
    }

    /// Exports a public [`PreKeyBundle`], optionally attaching the oldest unconsumed OPK.
    #[must_use]
    pub fn export_prekey_bundle(&self, include_opk: bool) -> PreKeyBundle {
        let one_time_prekey = if include_opk {
            self.one_time_prekeys
                .values()
                .next()
                .map(OneTimePreKeyPair::public_record)
        } else {
            None
        };
        PreKeyBundle {
            device_id: self.device_id.clone(),
            registration_id: self.identity.registration_id(),
            identity_sign_pub: *self.identity.signing_public_bytes(),
            identity_dh_pub: *self.identity.dh_public_bytes(),
            identity_key_version: self.identity.key_version(),
            signed_prekey: self.signed_prekey.public_record(),
            one_time_prekey,
        }
    }

    /// Returns the local device identifier.
    #[must_use]
    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// Returns a reference to the device identity key pair.
    #[must_use]
    pub const fn identity(&self) -> &IdentityKeyPair {
        &self.identity
    }

    /// Returns a reference to the active Signed `PreKey` pair.
    #[must_use]
    pub const fn signed_prekey(&self) -> &SignedPreKeyPair {
        &self.signed_prekey
    }

    /// Returns the count of currently unconsumed One-Time `PreKeys`.
    #[must_use]
    pub fn available_one_time_prekeys(&self) -> usize {
        self.one_time_prekeys.len()
    }

    /// Removes and returns a One-Time `PreKey` by `key_id` so it can never be reused.
    pub fn take_one_time_prekey(&mut self, key_id: u32) -> Option<OneTimePreKeyPair> {
        self.one_time_prekeys.remove(&key_id)
    }

    /// Exports all currently available One-Time `PreKey` public records for server upload.
    #[must_use]
    pub fn one_time_prekeys_public(&self, limit: usize) -> Vec<OneTimePreKeyPublic> {
        self.one_time_prekeys
            .values()
            .take(limit)
            .map(OneTimePreKeyPair::public_record)
            .collect()
    }

    pub(super) fn one_time_prekey_pairs(&self) -> impl Iterator<Item = &OneTimePreKeyPair> {
        self.one_time_prekeys.values()
    }

    pub(super) const fn next_spk_id(&self) -> u32 {
        self.next_spk_id
    }

    pub(super) const fn next_opk_id(&self) -> u32 {
        self.next_opk_id
    }

    pub(super) const fn from_persisted_parts(
        device_id: String,
        identity: IdentityKeyPair,
        signed_prekey: SignedPreKeyPair,
        one_time_prekeys: BTreeMap<u32, OneTimePreKeyPair>,
        next_signed_id: u32,
        next_one_time_id: u32,
    ) -> Self {
        Self {
            device_id,
            identity,
            signed_prekey,
            one_time_prekeys,
            next_spk_id: next_signed_id,
            next_opk_id: next_one_time_id,
        }
    }
}

fn build_spk_signature_payload(key_id: u32, spk_public: &[u8; 32]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(SPK_SIGNATURE_DOMAIN.len() + 4 + 32);
    payload.extend_from_slice(SPK_SIGNATURE_DOMAIN);
    payload.extend_from_slice(&key_id.to_be_bytes());
    payload.extend_from_slice(spk_public);
    payload
}

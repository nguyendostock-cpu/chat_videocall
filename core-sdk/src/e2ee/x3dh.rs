//! Extended Triple Diffie-Hellman (`X3DH`) asynchronous shared-secret agreement
//! (`US-033`, `ADR-010`, `api-design.md` §3.2 G).

use std::fmt;

use zeroize::Zeroize;

use super::crypto::{SecretKey32, X25519KeyPair, decode_b64_fixed, encode_b64, hkdf_sha256_expand};
use super::envelope::X3dhWireMetadata;
use super::error::E2eeError;
pub use super::prekeys::{
    DeviceKeyStore, IdentityKeyPair, MAX_ONE_TIME_PREKEYS, OneTimePreKeyPair, OneTimePreKeyPublic,
    PreKeyBundle, SignedPreKeyPair, SignedPreKeyPublic,
};

const X3DH_HKDF_INFO: &[u8] = b"chat-e2ee-v1-x3dh-shared-secret";
const X3DH_HKDF_SALT: [u8; 32] = [0_u8; 32];
const X3DH_F_PREFIX: [u8; 32] = [0xFF_u8; 32];

/// Output of the initiator side of `X3DH`.
pub struct X3dhInitiatorOutput {
    pub shared_secret: SecretKey32,
    pub associated_data: Vec<u8>,
    pub wire_metadata: X3dhWireMetadata,
    pub used_opk_id: Option<u32>,
    pub remote_spk_pub: [u8; 32],
}

impl fmt::Debug for X3dhInitiatorOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("X3dhInitiatorOutput")
            .field("shared_secret", &"[REDACTED]")
            .field("used_opk_id", &self.used_opk_id)
            .finish_non_exhaustive()
    }
}

/// Output of the responder side of `X3DH`.
pub struct X3dhResponderOutput {
    pub shared_secret: SecretKey32,
    pub associated_data: Vec<u8>,
    pub local_spk_pair: X25519KeyPair,
}

impl fmt::Debug for X3dhResponderOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("X3dhResponderOutput")
            .field("shared_secret", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

/// Executes initiator-side `X3DH` against a remote [`PreKeyBundle`].
///
/// Strictly verifies the remote Signed `PreKey` Ed25519 signature before any DH exchange.
pub fn x3dh_initiate(
    local: &DeviceKeyStore,
    remote_bundle: &PreKeyBundle,
) -> Result<X3dhInitiatorOutput, E2eeError> {
    remote_bundle.verify_signature()?;
    let ephemeral = X25519KeyPair::generate()?;

    let dh1 = local
        .identity()
        .diffie_hellman(&remote_bundle.signed_prekey.public_key)?;
    let dh2 = ephemeral.diffie_hellman(&remote_bundle.identity_dh_pub)?;
    let dh3 = ephemeral.diffie_hellman(&remote_bundle.signed_prekey.public_key)?;
    let (dh4, used_opk_id) = match &remote_bundle.one_time_prekey {
        Some(opk) => (
            Some(ephemeral.diffie_hellman(&opk.public_key)?),
            Some(opk.key_id),
        ),
        None => (None, None),
    };

    let shared_secret = derive_x3dh_shared_secret(&dh1, &dh2, &dh3, dh4.as_ref())?;
    let associated_data = build_x3dh_associated_data(
        local.identity().signing_public_bytes(),
        local.identity().dh_public_bytes(),
        &remote_bundle.identity_sign_pub,
        &remote_bundle.identity_dh_pub,
    );
    let wire_metadata = X3dhWireMetadata {
        initiator_id_sign_pub_b64: encode_b64(local.identity().signing_public_bytes()),
        initiator_id_dh_pub_b64: encode_b64(local.identity().dh_public_bytes()),
        initiator_ephemeral_pub_b64: encode_b64(ephemeral.public_bytes()),
        signed_prekey_id: remote_bundle.signed_prekey.key_id,
    };

    Ok(X3dhInitiatorOutput {
        shared_secret,
        associated_data,
        wire_metadata,
        used_opk_id,
        remote_spk_pub: remote_bundle.signed_prekey.public_key,
    })
}

/// Executes responder-side `X3DH` from wire metadata carried in the initial `X3DH_PREKEY` envelope.
pub fn x3dh_respond(
    local: &mut DeviceKeyStore,
    wire: &X3dhWireMetadata,
    opk_id: Option<u32>,
) -> Result<X3dhResponderOutput, E2eeError> {
    if local.signed_prekey().key_id != wire.signed_prekey_id {
        return Err(E2eeError::PreKeyNotFound(wire.signed_prekey_id));
    }
    let initiator_id_sign = decode_b64_fixed::<32>(&wire.initiator_id_sign_pub_b64)?;
    let initiator_id_dh = decode_b64_fixed::<32>(&wire.initiator_id_dh_pub_b64)?;
    let initiator_ephemeral = decode_b64_fixed::<32>(&wire.initiator_ephemeral_pub_b64)?;

    let local_spk = local.signed_prekey().key_pair.clone();
    let dh1 = local_spk.diffie_hellman(&initiator_id_dh)?;
    let dh2 = local.identity().diffie_hellman(&initiator_ephemeral)?;
    let dh3 = local_spk.diffie_hellman(&initiator_ephemeral)?;
    let dh4 = match opk_id {
        Some(id) => {
            let opk = local
                .take_one_time_prekey(id)
                .ok_or(E2eeError::PreKeyNotFound(id))?;
            Some(opk.key_pair.diffie_hellman(&initiator_ephemeral)?)
        }
        None => None,
    };

    let shared_secret = derive_x3dh_shared_secret(&dh1, &dh2, &dh3, dh4.as_ref())?;
    let associated_data = build_x3dh_associated_data(
        &initiator_id_sign,
        &initiator_id_dh,
        local.identity().signing_public_bytes(),
        local.identity().dh_public_bytes(),
    );

    Ok(X3dhResponderOutput {
        shared_secret,
        associated_data,
        local_spk_pair: local_spk,
    })
}

fn build_x3dh_associated_data(
    init_sign: &[u8; 32],
    init_dh: &[u8; 32],
    resp_sign: &[u8; 32],
    resp_dh: &[u8; 32],
) -> Vec<u8> {
    let mut ad = Vec::with_capacity(128);
    ad.extend_from_slice(init_sign);
    ad.extend_from_slice(init_dh);
    ad.extend_from_slice(resp_sign);
    ad.extend_from_slice(resp_dh);
    ad
}

fn derive_x3dh_shared_secret(
    dh1: &SecretKey32,
    dh2: &SecretKey32,
    dh3: &SecretKey32,
    dh4: Option<&SecretKey32>,
) -> Result<SecretKey32, E2eeError> {
    let mut ikm = Vec::with_capacity(32 * 5);
    ikm.extend_from_slice(&X3DH_F_PREFIX);
    ikm.extend_from_slice(dh1.as_bytes());
    ikm.extend_from_slice(dh2.as_bytes());
    ikm.extend_from_slice(dh3.as_bytes());
    if let Some(extra) = dh4 {
        ikm.extend_from_slice(extra.as_bytes());
    }
    let sk = hkdf_sha256_expand::<32>(Some(&X3DH_HKDF_SALT), &ikm, X3DH_HKDF_INFO);
    ikm.zeroize();
    Ok(SecretKey32::from_bytes(sk?))
}

#[cfg(test)]
#[path = "x3dh_tests.rs"]
mod tests;

//! Group E2EE `Sender Keys` store with symmetric chain ratcheting, Ed25519 authenticity &
//! immediate rotation when members leave or are kicked (`US-033` AC#1, `ADR-010`).

use std::collections::BTreeMap;

use super::crypto::{
    AEAD_NONCE_LEN, SecretKey32, aead_open, aead_seal, encode_b64, fill_random_array,
    hkdf_sha256_pair, verify_ed25519,
};
use super::envelope::{E2eeCipherEnvelope, E2eeCipherScheme, EnvelopeBuildInput};
use super::error::{DecryptionDesync, DesyncReason, E2eeError, MessageDecryptOutcome};
pub use super::sender_key_dist::{SenderKeyDistribution, SenderKeyState};
use super::sframe::{SframeKeyMaterial, derive_sframe_key_material};
use super::skipped_keys::MAX_SKIP_PER_MESSAGE;

const SENDER_KEY_CHAIN_INFO: &[u8] = b"chat-e2ee-v1-sender-key-chain";
const SENDER_KEY_CHAIN_SALT: [u8; 32] = [0x02_u8; 32];
const SENDER_KEY_SIG_DOMAIN: &[u8] = b"chat-e2ee-v1-sender-key-sig";

type PeerSenderKeyId = (String, String, String, u32);

/// Store owning local and peer Group Sender Keys with membership-change key rotation.
#[derive(Debug, Default)]
pub struct GroupSenderKeyStore {
    own_keys: BTreeMap<String, SenderKeyState>,
    peer_keys: BTreeMap<PeerSenderKeyId, SenderKeyState>,
}

impl GroupSenderKeyStore {
    /// Creates an empty group sender key store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Initializes the local member's Sender Key (`key_generation = 1`, `sframe_epoch = 1`).
    pub fn create_own_sender_key(
        &mut self,
        conversation_id: impl Into<String>,
        user_id: impl Into<String>,
        device_id: impl Into<String>,
    ) -> Result<SenderKeyDistribution, E2eeError> {
        let conv_id = conversation_id.into();
        let state =
            SenderKeyState::generate_own(conv_id.clone(), user_id.into(), device_id.into(), 1, 1)?;
        let dist = state.export_distribution();
        self.own_keys.insert(conv_id, state);
        Ok(dist)
    }

    /// Rotates the local Sender Key & `SFrame` epoch immediately when a member leaves or is kicked.
    ///
    /// Purges all stored sender keys belonging to `removed_user_id` so the departed member
    /// cannot decrypt any future group message or `SFrame` media frame (`US-033` AC#1).
    pub fn rotate_on_membership_change(
        &mut self,
        conversation_id: &str,
        user_id: &str,
        device_id: &str,
        removed_user_id: Option<&str>,
    ) -> Result<SenderKeyDistribution, E2eeError> {
        if let Some(removed) = removed_user_id {
            self.peer_keys
                .retain(|(cid, uid, _, _), _| !(cid == conversation_id && uid == removed));
        }
        let (next_gen, next_epoch) = match self.own_keys.get(conversation_id) {
            Some(prev) => (
                prev.key_generation.saturating_add(1),
                prev.sframe_epoch.saturating_add(1),
            ),
            None => (1, 1),
        };
        let rotated = SenderKeyState::generate_own(
            conversation_id.to_owned(),
            user_id.to_owned(),
            device_id.to_owned(),
            next_gen,
            next_epoch,
        )?;
        let dist = rotated.export_distribution();
        self.own_keys.insert(conversation_id.to_owned(), rotated);
        Ok(dist)
    }

    /// Imports a peer's [`SenderKeyDistribution`] received over a 1-1 Double Ratchet channel.
    pub fn import_distribution(&mut self, dist: &SenderKeyDistribution) -> Result<(), E2eeError> {
        let state = SenderKeyState::from_distribution(dist)?;
        let key_id = (
            state.conversation_id.clone(),
            state.sender_user_id.clone(),
            state.sender_device_id.clone(),
            state.key_generation,
        );
        self.peer_keys.insert(key_id, state);
        Ok(())
    }

    /// Encrypts and Ed25519-signs a group message using the active local Sender Key.
    pub fn encrypt_group_message(
        &mut self,
        conversation_id: &str,
        plaintext: &[u8],
    ) -> Result<E2eeCipherEnvelope, E2eeError> {
        let state = self
            .own_keys
            .get_mut(conversation_id)
            .ok_or_else(|| missing_own_sender_key(conversation_id))?;
        let signing_pair = state
            .signing_pair
            .as_ref()
            .ok_or(E2eeError::CryptoFailure("missing sender signing key"))?;
        let (next_ck, msg_key) = kdf_sender_chain(&state.chain_key)?;
        let nonce: [u8; AEAD_NONCE_LEN] = fill_random_array()?;
        let mut envelope = E2eeCipherEnvelope::build(EnvelopeBuildInput {
            scheme: E2eeCipherScheme::SenderKey,
            sender_device_id: &state.sender_device_id,
            key_gen: state.key_generation,
            ratchet_pub: None,
            counter: state.iteration,
            prev_chain_len: 0,
            opk_id: None,
            nonce,
            ciphertext: Vec::new(),
            x3dh: None,
            signature: None,
        });
        let aad = build_sender_key_aad(conversation_id, &envelope);
        let ciphertext = aead_seal(&msg_key, &nonce, &aad, plaintext)?;
        let sig_payload = build_signature_payload(&aad, &nonce, &ciphertext);
        envelope.ct_b64 = encode_b64(&ciphertext);
        envelope.sig_b64 = Some(encode_b64(&signing_pair.sign(&sig_payload)));
        let _ = envelope.encode_bytes()?;
        state.chain_key = next_ck;
        state.iteration = state.iteration.saturating_add(1);
        Ok(envelope)
    }

    /// Authenticates and decrypts a group `SENDER_KEY` envelope, returning structured
    /// [`DecryptionDesync`] on missing key, invalid signature, or AEAD failure.
    pub fn decrypt_group_message(
        &mut self,
        conversation_id: &str,
        sender_user_id: &str,
        envelope: &E2eeCipherEnvelope,
    ) -> MessageDecryptOutcome {
        if envelope.validate().is_err() || envelope.scheme != E2eeCipherScheme::SenderKey {
            return group_desync(
                conversation_id,
                sender_user_id,
                &envelope.sender_device_id,
                DesyncReason::MalformedEnvelope,
            );
        }
        let key_id = (
            conversation_id.to_owned(),
            sender_user_id.to_owned(),
            envelope.sender_device_id.clone(),
            envelope.key_gen,
        );
        let Some(state) = self.peer_keys.get_mut(&key_id) else {
            return group_desync(
                conversation_id,
                sender_user_id,
                &envelope.sender_device_id,
                DesyncReason::SenderKeyMissing,
            );
        };
        decrypt_with_sender_state(state, conversation_id, sender_user_id, envelope)
    }

    /// Ensures a CSPRNG-backed local Sender Key exists for `conversation_id` at `target_epoch`.
    ///
    /// If no local Sender Key exists yet, generates a fresh 256-bit `SystemRandom` chain key at
    /// `target_epoch`. If an existing key is at a different epoch, rotates to a fresh CSPRNG key
    /// with incremented `key_generation` (`SEC-G4-H01`).
    pub fn ensure_own_sender_key_for_epoch(
        &mut self,
        conversation_id: &str,
        user_id: &str,
        device_id: &str,
        target_epoch: u32,
    ) -> Result<(u32, Option<SenderKeyDistribution>), E2eeError> {
        if target_epoch == 0 {
            return Err(E2eeError::SframeInvalidFrame("invalid sframe epoch"));
        }
        let next_gen = match self.own_keys.get(conversation_id) {
            Some(existing) if existing.sframe_epoch == target_epoch => {
                return Ok((existing.key_generation, None));
            }
            Some(existing) => existing.key_generation.saturating_add(1),
            None => 1,
        };
        let state = SenderKeyState::generate_own(
            conversation_id.to_owned(),
            user_id.to_owned(),
            device_id.to_owned(),
            next_gen,
            target_epoch,
        )?;
        let dist = state.export_distribution();
        self.own_keys.insert(conversation_id.to_owned(), state);
        Ok((next_gen, Some(dist)))
    }

    /// Derives `SFrame` media encryption material from the local Sender Key for an SFU call.
    pub fn derive_own_sframe_key(
        &self,
        conversation_id: &str,
        room_id: &str,
        key_id: u32,
    ) -> Result<SframeKeyMaterial, E2eeError> {
        let state = self
            .own_keys
            .get(conversation_id)
            .ok_or_else(|| missing_own_sender_key(conversation_id))?;
        derive_sframe_key_material(&state.chain_key, room_id, state.sframe_epoch, key_id)
    }

    /// Returns the current own `(key_generation, sframe_epoch)` for a conversation, if active.
    #[must_use]
    pub fn own_generation_and_epoch(&self, conversation_id: &str) -> Option<(u32, u32)> {
        self.own_keys
            .get(conversation_id)
            .map(|state| (state.key_generation, state.sframe_epoch))
    }

    /// Exports the active own [`SenderKeyDistribution`] for a conversation, if initialized.
    #[must_use]
    pub fn export_own_distribution(&self, conversation_id: &str) -> Option<SenderKeyDistribution> {
        self.own_keys
            .get(conversation_id)
            .map(SenderKeyState::export_distribution)
    }
}

fn decrypt_with_sender_state(
    state: &mut SenderKeyState,
    conversation_id: &str,
    sender_user_id: &str,
    envelope: &E2eeCipherEnvelope,
) -> MessageDecryptOutcome {
    let (Ok(nonce), Ok(ct), Ok(sig)) = (
        envelope.nonce_bytes(),
        envelope.ciphertext_bytes(),
        envelope.signature_bytes(),
    ) else {
        return group_desync(
            conversation_id,
            sender_user_id,
            &envelope.sender_device_id,
            DesyncReason::MalformedEnvelope,
        );
    };
    let aad = build_sender_key_aad(conversation_id, envelope);
    let sig_payload = build_signature_payload(&aad, &nonce, &ct);
    if verify_ed25519(&state.signing_pub, &sig_payload, &sig).is_err() {
        return group_desync(
            conversation_id,
            sender_user_id,
            &envelope.sender_device_id,
            DesyncReason::InvalidSignature,
        );
    }
    let msg_key = match resolve_sender_message_key(state, envelope.counter) {
        Ok(key) => key,
        Err(reason) => {
            return group_desync(
                conversation_id,
                sender_user_id,
                &envelope.sender_device_id,
                reason,
            );
        }
    };
    match aead_open(&msg_key, &nonce, &aad, &ct) {
        Ok(plain) => MessageDecryptOutcome::Decrypted(plain),
        Err(_) => group_desync(
            conversation_id,
            sender_user_id,
            &envelope.sender_device_id,
            DesyncReason::AeadAuthenticationFailed,
        ),
    }
}

fn resolve_sender_message_key(
    state: &mut SenderKeyState,
    counter: u32,
) -> Result<SecretKey32, DesyncReason> {
    if let Some(skipped) = state.skipped_keys.remove(&counter) {
        return Ok(skipped);
    }
    if counter < state.iteration || counter.saturating_sub(state.iteration) > MAX_SKIP_PER_MESSAGE {
        return Err(DesyncReason::CounterOutOfWindow);
    }
    while state.iteration < counter {
        let (next_ck, skipped_key) = kdf_sender_chain(&state.chain_key)
            .map_err(|_| DesyncReason::AeadAuthenticationFailed)?;
        state.skipped_keys.insert(state.iteration, skipped_key);
        state.chain_key = next_ck;
        state.iteration = state.iteration.saturating_add(1);
    }
    let (next_ck, msg_key) =
        kdf_sender_chain(&state.chain_key).map_err(|_| DesyncReason::AeadAuthenticationFailed)?;
    state.chain_key = next_ck;
    state.iteration = state.iteration.saturating_add(1);
    Ok(msg_key)
}

fn kdf_sender_chain(chain_key: &SecretKey32) -> Result<(SecretKey32, SecretKey32), E2eeError> {
    hkdf_sha256_pair(
        &SENDER_KEY_CHAIN_SALT,
        chain_key.as_bytes(),
        SENDER_KEY_CHAIN_INFO,
    )
}

fn build_sender_key_aad(conversation_id: &str, envelope: &E2eeCipherEnvelope) -> Vec<u8> {
    let header = envelope.header_aad();
    let mut aad = Vec::with_capacity(conversation_id.len() + 1 + header.len());
    aad.extend_from_slice(conversation_id.as_bytes());
    aad.push(0);
    aad.extend_from_slice(&header);
    aad
}

fn build_signature_payload(aad: &[u8], nonce: &[u8; AEAD_NONCE_LEN], ciphertext: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(
        SENDER_KEY_SIG_DOMAIN.len() + aad.len() + AEAD_NONCE_LEN + ciphertext.len(),
    );
    payload.extend_from_slice(SENDER_KEY_SIG_DOMAIN);
    payload.extend_from_slice(aad);
    payload.extend_from_slice(nonce);
    payload.extend_from_slice(ciphertext);
    payload
}

fn missing_own_sender_key(conversation_id: &str) -> E2eeError {
    E2eeError::SenderKeyNotFound {
        conversation_id: conversation_id.to_owned(),
        sender_device_id: String::new(),
        key_generation: 0,
    }
}

fn group_desync(
    conversation_id: &str,
    sender_user_id: &str,
    sender_device_id: &str,
    reason: DesyncReason,
) -> MessageDecryptOutcome {
    MessageDecryptOutcome::Desync(DecryptionDesync::rekey_required(
        conversation_id,
        sender_user_id,
        sender_device_id,
        reason,
    ))
}

#[cfg(test)]
#[path = "sender_keys_tests.rs"]
mod tests;

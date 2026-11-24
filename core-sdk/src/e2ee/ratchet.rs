//! Signal Double Ratchet (`1-1` E2EE) with bounded skipped-message keys & structured
//! `DecryptionDesync` recovery (`US-033` AC#1, AC#4; `ADR-010`).

use std::fmt;

use serde::{Deserialize, Serialize};

use super::crypto::{
    AEAD_NONCE_LEN, Redacted, SecretKey32, X25519KeyPair, aead_open, aead_seal, fill_random_array,
    hkdf_sha256_pair,
};
use super::envelope::{E2eeCipherEnvelope, E2eeCipherScheme, EnvelopeBuildInput, X3dhWireMetadata};
use super::error::{DecryptionDesync, DesyncReason, E2eeError, MessageDecryptOutcome};
use super::skipped_keys::SkippedKeyCache;
pub use super::skipped_keys::{MAX_SKIP_MESSAGE_KEYS, MAX_SKIP_PER_MESSAGE};
use super::x3dh::{X3dhInitiatorOutput, X3dhResponderOutput};

const RATCHET_RK_INFO: &[u8] = b"chat-e2ee-v1-dr-root-chain";
const RATCHET_CK_INFO: &[u8] = b"chat-e2ee-v1-dr-chain-msg";
const RATCHET_CK_SALT: [u8; 32] = [0x01_u8; 32];

/// Lifecycle state of a 1-1 Double Ratchet session (`database-design.md` `e2ee_sessions.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RatchetSessionState {
    Active,
    Desynced,
    Rekeying,
}

/// Session identity metadata shared across Double Ratchet constructors.
#[derive(Debug, Clone)]
pub struct RatchetSessionMeta {
    pub session_id: String,
    pub conversation_id: String,
    pub local_device_id: String,
    pub peer_user_id: String,
    pub peer_device_id: String,
}

/// 1-1 Double Ratchet session state with DH ratchet, symmetric chains, and bounded skipped keys.
pub struct DoubleRatchetSession {
    meta: RatchetSessionMeta,
    root_key: SecretKey32,
    dh_self: X25519KeyPair,
    dh_remote: Option<[u8; 32]>,
    send_chain_key: Option<SecretKey32>,
    recv_chain_key: Option<SecretKey32>,
    send_msg_num: u32,
    recv_msg_num: u32,
    prev_send_chain_len: u32,
    skipped_keys: SkippedKeyCache<([u8; 32], u32)>,
    pending_x3dh: Option<(X3dhWireMetadata, Option<u32>)>,
    associated_data: Vec<u8>,
    state: RatchetSessionState,
}

impl fmt::Debug for DoubleRatchetSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DoubleRatchetSession")
            .field("session_id", &self.meta.session_id)
            .field("conversation_id", &self.meta.conversation_id)
            .field("peer_user_id", &self.meta.peer_user_id)
            .field("peer_device_id", &self.meta.peer_device_id)
            .field("send_msg_num", &self.send_msg_num)
            .field("recv_msg_num", &self.recv_msg_num)
            .field("skipped_keys_len", &self.skipped_keys.len())
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl DoubleRatchetSession {
    /// Initializes an initiator Double Ratchet session immediately after [`super::x3dh::x3dh_initiate`].
    pub fn init_initiator(
        meta: RatchetSessionMeta,
        x3dh: X3dhInitiatorOutput,
    ) -> Result<Self, E2eeError> {
        let dh_self = X25519KeyPair::generate()?;
        let dh_out = dh_self.diffie_hellman(&x3dh.remote_spk_pub)?;
        let (root_key, send_chain_key) = kdf_root_key(&x3dh.shared_secret, &dh_out)?;

        Ok(Self {
            meta,
            root_key,
            dh_self,
            dh_remote: Some(x3dh.remote_spk_pub),
            send_chain_key: Some(send_chain_key),
            recv_chain_key: None,
            send_msg_num: 0,
            recv_msg_num: 0,
            prev_send_chain_len: 0,
            skipped_keys: SkippedKeyCache::new(),
            pending_x3dh: Some((x3dh.wire_metadata, x3dh.used_opk_id)),
            associated_data: x3dh.associated_data,
            state: RatchetSessionState::Active,
        })
    }

    /// Initializes a responder Double Ratchet session immediately after [`super::x3dh::x3dh_respond`].
    #[must_use]
    pub fn init_responder(meta: RatchetSessionMeta, x3dh: X3dhResponderOutput) -> Self {
        Self {
            meta,
            root_key: x3dh.shared_secret,
            dh_self: x3dh.local_spk_pair,
            dh_remote: None,
            send_chain_key: None,
            recv_chain_key: None,
            send_msg_num: 0,
            recv_msg_num: 0,
            prev_send_chain_len: 0,
            skipped_keys: SkippedKeyCache::new(),
            pending_x3dh: None,
            associated_data: x3dh.associated_data,
            state: RatchetSessionState::Active,
        }
    }

    /// Returns the current lifecycle state (`Active`, `Desynced`, `Rekeying`).
    #[must_use]
    pub const fn state(&self) -> RatchetSessionState {
        self.state
    }

    /// Transitions the session into `Rekeying` during automatic recovery after desync.
    pub const fn begin_rekey(&mut self) {
        self.state = RatchetSessionState::Rekeying;
    }

    /// Returns the current number of cached out-of-order skipped message keys (`<= 256`).
    #[must_use]
    pub fn skipped_keys_count(&self) -> usize {
        self.skipped_keys.len()
    }

    /// Encrypts `plaintext` into a validated v1 [`E2eeCipherEnvelope`] (`<= 32 KiB`).
    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<E2eeCipherEnvelope, E2eeError> {
        if self.state != RatchetSessionState::Active {
            return Err(E2eeError::SessionRequiresRekey);
        }
        let send_ck = self
            .send_chain_key
            .as_ref()
            .ok_or(E2eeError::SessionRequiresRekey)?;
        let (next_ck, message_key) = kdf_chain_key(send_ck)?;
        let nonce: [u8; AEAD_NONCE_LEN] = fill_random_array()?;
        let (scheme, x3dh, opk_id) = match &self.pending_x3dh {
            Some((wire, opk)) if self.send_msg_num == 0 => {
                (E2eeCipherScheme::X3dhPreKey, Some(wire.clone()), *opk)
            }
            _ => (E2eeCipherScheme::DoubleRatchet, None, None),
        };
        let mut envelope = self.build_envelope(scheme, x3dh, opk_id, nonce, Vec::new());
        let aad = self.combined_aad(&envelope);
        let ciphertext = aead_seal(&message_key, &nonce, &aad, plaintext)?;
        envelope.ct_b64 = super::crypto::encode_b64(&ciphertext);
        let _ = envelope.encode_bytes()?;
        self.send_chain_key = Some(next_ck);
        self.send_msg_num = self.send_msg_num.saturating_add(1);
        Ok(envelope)
    }

    /// Decrypts a 1-1 [`E2eeCipherEnvelope`], handling out-of-order delivery and returning a
    /// structured [`DecryptionDesync`] on any failure (never garbage plaintext).
    pub fn decrypt(&mut self, envelope: &E2eeCipherEnvelope) -> MessageDecryptOutcome {
        if let Err(reason) = validate_ratchet_envelope(envelope) {
            return self.mark_desync(reason);
        }
        let Ok(remote_pub) = envelope.ratchet_public_bytes() else {
            return self.mark_desync(DesyncReason::MalformedEnvelope);
        };
        if let Some(outcome) = self.try_decrypt_skipped(remote_pub, envelope) {
            return outcome;
        }
        if self.state != RatchetSessionState::Active {
            return self.build_desync(DesyncReason::SessionMissing);
        }
        self.decrypt_ratchet_step(remote_pub, envelope)
    }

    fn build_envelope(
        &self,
        scheme: E2eeCipherScheme,
        x3dh: Option<X3dhWireMetadata>,
        opk_id: Option<u32>,
        nonce: [u8; AEAD_NONCE_LEN],
        ciphertext: Vec<u8>,
    ) -> E2eeCipherEnvelope {
        E2eeCipherEnvelope::build(EnvelopeBuildInput {
            scheme,
            sender_device_id: &self.meta.local_device_id,
            key_gen: 1,
            ratchet_pub: Some(self.dh_self.public_bytes()),
            counter: self.send_msg_num,
            prev_chain_len: self.prev_send_chain_len,
            opk_id,
            nonce,
            ciphertext,
            x3dh,
            signature: None,
        })
    }

    fn try_decrypt_skipped(
        &mut self,
        remote_pub: [u8; 32],
        envelope: &E2eeCipherEnvelope,
    ) -> Option<MessageDecryptOutcome> {
        let key_id = (remote_pub, envelope.counter);
        let msg_key = self.skipped_keys.get(&key_id)?.clone();
        let outcome = self.open_with_key(&msg_key, envelope);
        if matches!(outcome, MessageDecryptOutcome::Decrypted(_)) {
            self.skipped_keys.remove(&key_id);
        }
        Some(outcome)
    }

    fn decrypt_ratchet_step(
        &mut self,
        remote_pub: [u8; 32],
        envelope: &E2eeCipherEnvelope,
    ) -> MessageDecryptOutcome {
        if self.dh_remote.is_none_or(|cur| cur != remote_pub) {
            if let Err(reason) = self.skip_message_keys(envelope.prev_chain_len) {
                return self.mark_desync(reason);
            }
            if let Err(reason) = self.perform_dh_ratchet(remote_pub) {
                return self.mark_desync(reason);
            }
        }
        if envelope.counter < self.recv_msg_num {
            return self.mark_desync(DesyncReason::CounterOutOfWindow);
        }
        if let Err(reason) = self.skip_message_keys(envelope.counter) {
            return self.mark_desync(reason);
        }
        let Some(recv_ck) = self.recv_chain_key.as_ref() else {
            return self.mark_desync(DesyncReason::SessionMissing);
        };
        let Ok((next_ck, msg_key)) = kdf_chain_key(recv_ck) else {
            return self.mark_desync(DesyncReason::AeadAuthenticationFailed);
        };
        let outcome = self.open_with_key(&msg_key, envelope);
        if matches!(outcome, MessageDecryptOutcome::Decrypted(_)) {
            self.recv_chain_key = Some(next_ck);
            self.recv_msg_num = self.recv_msg_num.saturating_add(1);
            self.pending_x3dh = None;
            return outcome;
        }
        self.state = RatchetSessionState::Desynced;
        outcome
    }

    fn perform_dh_ratchet(&mut self, remote_pub: [u8; 32]) -> Result<(), DesyncReason> {
        self.prev_send_chain_len = self.send_msg_num;
        self.send_msg_num = 0;
        self.recv_msg_num = 0;
        self.dh_remote = Some(remote_pub);

        let dh_recv = self
            .dh_self
            .diffie_hellman(&remote_pub)
            .map_err(|_| DesyncReason::MalformedEnvelope)?;
        let (rk_after_recv, recv_ck) = kdf_root_key(&self.root_key, &dh_recv)
            .map_err(|_| DesyncReason::AeadAuthenticationFailed)?;

        let new_dh_self =
            X25519KeyPair::generate().map_err(|_| DesyncReason::AeadAuthenticationFailed)?;
        let dh_send = new_dh_self
            .diffie_hellman(&remote_pub)
            .map_err(|_| DesyncReason::MalformedEnvelope)?;
        let (rk_after_send, send_ck) = kdf_root_key(&rk_after_recv, &dh_send)
            .map_err(|_| DesyncReason::AeadAuthenticationFailed)?;

        self.root_key = rk_after_send;
        self.recv_chain_key = Some(recv_ck);
        self.send_chain_key = Some(send_ck);
        self.dh_self = new_dh_self;
        Ok(())
    }

    fn skip_message_keys(&mut self, until: u32) -> Result<(), DesyncReason> {
        let Some(remote_pub) = self.dh_remote else {
            return Ok(());
        };
        let Some(mut chain_key) = self.recv_chain_key.clone() else {
            return Ok(());
        };
        if until < self.recv_msg_num {
            return Ok(());
        }
        if until.saturating_sub(self.recv_msg_num) > MAX_SKIP_PER_MESSAGE {
            return Err(DesyncReason::CounterOutOfWindow);
        }
        while self.recv_msg_num < until {
            let (next_ck, msg_key) =
                kdf_chain_key(&chain_key).map_err(|_| DesyncReason::AeadAuthenticationFailed)?;
            self.skipped_keys
                .insert((remote_pub, self.recv_msg_num), msg_key);
            chain_key = next_ck;
            self.recv_msg_num = self.recv_msg_num.saturating_add(1);
        }
        self.recv_chain_key = Some(chain_key);
        Ok(())
    }

    fn open_with_key(
        &self,
        msg_key: &SecretKey32,
        envelope: &E2eeCipherEnvelope,
    ) -> MessageDecryptOutcome {
        let (Ok(nonce), Ok(ct)) = (envelope.nonce_bytes(), envelope.ciphertext_bytes()) else {
            return self.build_desync(DesyncReason::MalformedEnvelope);
        };
        let aad = self.combined_aad(envelope);
        match aead_open(msg_key, &nonce, &aad, &ct) {
            Ok(plain) => MessageDecryptOutcome::Decrypted(plain),
            Err(_) => self.build_desync(DesyncReason::AeadAuthenticationFailed),
        }
    }

    fn combined_aad(&self, envelope: &E2eeCipherEnvelope) -> Vec<u8> {
        let header = envelope.header_aad();
        let mut aad = Vec::with_capacity(self.associated_data.len().saturating_add(header.len()));
        aad.extend_from_slice(&self.associated_data);
        aad.extend_from_slice(&header);
        aad
    }

    fn mark_desync(&mut self, reason: DesyncReason) -> MessageDecryptOutcome {
        self.state = RatchetSessionState::Desynced;
        self.build_desync(reason)
    }

    fn build_desync(&self, reason: DesyncReason) -> MessageDecryptOutcome {
        MessageDecryptOutcome::Desync(DecryptionDesync::rekey_required(
            &self.meta.conversation_id,
            &self.meta.peer_user_id,
            &self.meta.peer_device_id,
            reason,
        ))
    }
}

/// Convenience helper for converting a decrypted 1-1 message directly to zeroized UTF-8 text.
pub fn decrypt_ratchet_utf8(
    session: &mut DoubleRatchetSession,
    envelope: &E2eeCipherEnvelope,
) -> Result<Redacted<String>, DecryptionDesync> {
    let outcome = session.decrypt(envelope);
    outcome.into_utf8_text(
        &session.meta.conversation_id,
        &session.meta.peer_user_id,
        &session.meta.peer_device_id,
    )
}

fn validate_ratchet_envelope(envelope: &E2eeCipherEnvelope) -> Result<(), DesyncReason> {
    if envelope.validate().is_err() {
        return Err(DesyncReason::MalformedEnvelope);
    }
    match envelope.scheme {
        E2eeCipherScheme::X3dhPreKey | E2eeCipherScheme::DoubleRatchet => Ok(()),
        E2eeCipherScheme::SenderKey => Err(DesyncReason::MalformedEnvelope),
    }
}

fn kdf_root_key(
    root_key: &SecretKey32,
    dh_out: &SecretKey32,
) -> Result<(SecretKey32, SecretKey32), E2eeError> {
    hkdf_sha256_pair(root_key.as_bytes(), dh_out.as_bytes(), RATCHET_RK_INFO)
}

fn kdf_chain_key(chain_key: &SecretKey32) -> Result<(SecretKey32, SecretKey32), E2eeError> {
    hkdf_sha256_pair(&RATCHET_CK_SALT, chain_key.as_bytes(), RATCHET_CK_INFO)
}

#[cfg(test)]
#[path = "ratchet_tests.rs"]
mod tests;

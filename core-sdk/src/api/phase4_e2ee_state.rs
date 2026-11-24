//! Isolated E2EE runtime state owned by [`super::phase4_state::Phase4RuntimeState`]:
//! persisted `DeviceKeyStore`, `IdentityTrustStore`, `GroupSenderKeyStore`, 1-1 `DoubleRatchetSession`s,
//! and per-conversation E2EE/SFrame flags (`BLK-G3-P4-01`, `US-033`).

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, RwLock};

use crate::e2ee::{
    DecryptionDesync, DesyncReason, DeviceKeyStore, DoubleRatchetSession, E2eeCipherEnvelope,
    GroupSenderKeyStore, IdentityTrustStore, KeyChangeEvent, MessageDecryptOutcome,
};

use super::error::{CoreError, CoreErrorCode};

pub(super) type DrSessionKey = (String, String, String);

/// Conversation-level E2EE configuration tracked in runtime memory and persisted in `local_meta`.
#[derive(Debug, Clone)]
pub(super) struct ConversationE2eeRuntime {
    pub(super) e2ee_enabled: bool,
    pub(super) sframe_enabled: bool,
    pub(super) sframe_epoch: u32,
    pub(super) key_changes: Vec<KeyChangeEvent>,
    pub(super) desync_message_ids: HashSet<String>,
}

impl Default for ConversationE2eeRuntime {
    fn default() -> Self {
        Self {
            e2ee_enabled: false,
            sframe_enabled: false,
            sframe_epoch: 1,
            key_changes: Vec::new(),
            desync_message_ids: HashSet::new(),
        }
    }
}

/// Thread-safe holder for all in-memory E2EE cryptographic stores and session maps.
#[derive(Default)]
pub(super) struct E2eeRuntimeState {
    loaded_identity: RwLock<Option<(String, String)>>,
    device_keys: Mutex<Option<DeviceKeyStore>>,
    trust: Mutex<Option<IdentityTrustStore>>,
    sender_keys: Mutex<GroupSenderKeyStore>,
    dr_sessions: Mutex<HashMap<DrSessionKey, DoubleRatchetSession>>,
    conversations: RwLock<HashMap<String, ConversationE2eeRuntime>>,
}

impl E2eeRuntimeState {
    #[must_use]
    pub(super) fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub(super) fn has_matching_identity(&self, user_id: &str, device_id: &str) -> bool {
        self.loaded_identity.read().ok().is_some_and(|g| {
            g.as_ref()
                .is_some_and(|(u, d)| u == user_id && d == device_id)
        })
    }

    pub(super) fn install_device_keys(
        &self,
        user_id: &str,
        store: DeviceKeyStore,
    ) -> Result<(), CoreError> {
        let device_id = store.device_id().to_owned();
        let sign_pub = *store.identity().signing_public_bytes();
        let dh_pub = *store.identity().dh_public_bytes();
        {
            let mut guard = self
                .device_keys
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            *guard = Some(store);
        }
        {
            let mut guard = self
                .trust
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            *guard = Some(IdentityTrustStore::new(user_id, sign_pub, dh_pub));
        }
        if let Ok(mut guard) = self.loaded_identity.write() {
            *guard = Some((user_id.to_owned(), device_id));
        }
        Ok(())
    }

    pub(super) fn with_device_keys<R>(
        &self,
        f: impl FnOnce(&mut DeviceKeyStore) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        let mut guard = self
            .device_keys
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        let store = guard
            .as_mut()
            .ok_or_else(|| CoreError::from_code(CoreErrorCode::Internal))?;
        f(store)
    }

    pub(super) fn with_trust_store<R>(
        &self,
        f: impl FnOnce(&mut IdentityTrustStore) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        let mut guard = self
            .trust
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        let store = guard
            .as_mut()
            .ok_or_else(|| CoreError::from_code(CoreErrorCode::Internal))?;
        f(store)
    }

    pub(super) fn with_sender_keys<R>(
        &self,
        f: impl FnOnce(&mut GroupSenderKeyStore) -> Result<R, CoreError>,
    ) -> Result<R, CoreError> {
        let mut guard = self
            .sender_keys
            .lock()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        f(&mut guard)
    }

    pub(super) fn store_dr_session(&self, key: DrSessionKey, session: DoubleRatchetSession) {
        if let Ok(mut guard) = self.dr_sessions.lock() {
            guard.insert(key, session);
        }
    }

    pub(super) fn decrypt_with_dr_session(
        &self,
        key: &DrSessionKey,
        envelope: &E2eeCipherEnvelope,
    ) -> MessageDecryptOutcome {
        if let Ok(mut guard) = self.dr_sessions.lock()
            && let Some(session) = guard.get_mut(key)
        {
            return session.decrypt(envelope);
        }
        MessageDecryptOutcome::Desync(DecryptionDesync::rekey_required(
            &key.0,
            &key.1,
            &key.2,
            DesyncReason::SessionMissing,
        ))
    }

    #[must_use]
    pub(super) fn get_conv(&self, conv_id: &str) -> ConversationE2eeRuntime {
        self.conversations
            .read()
            .ok()
            .and_then(|g| g.get(conv_id).cloned())
            .unwrap_or_default()
    }

    pub(super) fn update_conv(
        &self,
        conv_id: &str,
        f: impl FnOnce(&mut ConversationE2eeRuntime),
    ) -> ConversationE2eeRuntime {
        if let Ok(mut guard) = self.conversations.write() {
            let entry = guard.entry(conv_id.to_owned()).or_default();
            f(entry);
            return entry.clone();
        }
        ConversationE2eeRuntime::default()
    }

    pub(super) fn record_key_change(&self, conv_id: &str, kc: KeyChangeEvent) {
        let _ = self.update_conv(conv_id, |entry| {
            entry.key_changes.retain(|existing| {
                !(existing.peer_user_id == kc.peer_user_id
                    && existing.peer_device_id == kc.peer_device_id)
            });
            entry.key_changes.push(kc);
        });
    }
}

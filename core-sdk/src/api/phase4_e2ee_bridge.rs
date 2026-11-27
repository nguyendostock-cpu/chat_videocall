//! `OutboxE2eeEncryptor` + `InboundE2eeDecryptor` bridge connecting `Phase4RuntimeState`,
//! `GroupSenderKeyStore`, `DoubleRatchetSession`, and `IdentityTrustStore` into `OutboxDispatcher`
//! and `WatermarkSyncEngine` (`BLK-G3-P4-01`, `US-033`, `BLK-W53-01`, `SEC-W53-H01`).

use std::fmt;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use chat_proto::v1 as proto;

use crate::e2ee::{E2eeCipherEnvelope, E2eeCipherScheme};
use crate::secrets::SecretStore;
use crate::storage::{LocalStorage, MessageRow};
use crate::sync::outbox::e2ee_media_meta::reconstruct_e2ee_media_payload_json;
use crate::sync::{InboundDecryptResult, InboundE2eeDecryptor, OutboxE2eeEncryptor};
use crate::transport::{CoreErrorCode as TransportCode, HttpClient, TransportError};

use super::phase4_e2ee_bridge_helpers::{
    clear_desync_id, decrypt_ratchet_envelope, decrypt_sender_key_envelope,
    metadata_has_e2ee_desync, observe_sender_trust, record_desync_id,
};
use super::phase4_e2ee_pipeline::{ensure_persisted_e2ee_keys, push_sender_key_distribution};
use super::phase4_state::Phase4RuntimeState;

/// Non-cyclic runtime bridge shared by `OutboxDispatcher` and `WatermarkSyncEngine`.
#[derive(Clone)]
pub(super) struct CoreE2eeSyncBridge {
    phase4: Arc<Phase4RuntimeState>,
    http: HttpClient,
    storage: LocalStorage,
    secret_store: Arc<dyn SecretStore>,
    current_user_id: Arc<RwLock<Option<String>>>,
}

impl fmt::Debug for CoreE2eeSyncBridge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreE2eeSyncBridge").finish_non_exhaustive()
    }
}

impl CoreE2eeSyncBridge {
    #[must_use]
    pub(super) const fn new(
        phase4: Arc<Phase4RuntimeState>,
        http: HttpClient,
        storage: LocalStorage,
        secret_store: Arc<dyn SecretStore>,
        current_user_id: Arc<RwLock<Option<String>>>,
    ) -> Self {
        Self {
            phase4,
            http,
            storage,
            secret_store,
            current_user_id,
        }
    }

    fn identity_pair(&self) -> (String, String) {
        let uid = self
            .current_user_id
            .read()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| "self".to_owned());
        let did = self
            .http
            .current_device_id()
            .filter(|d| !d.trim().is_empty())
            .unwrap_or_else(|| "local-device".to_owned());
        (uid, did)
    }

    async fn is_conv_e2ee_enabled(&self, conv_id: &str) -> bool {
        if self.phase4.get_conv_e2ee(conv_id).e2ee_enabled {
            return true;
        }
        let meta_key = format!("e2ee_conv:{conv_id}");
        if let Ok(Some(raw)) = self.storage.reader().get_local_meta(&meta_key).await {
            let parts: Vec<&str> = raw.split(':').collect();
            if parts.len() == 3 {
                let enabled = parts.first().copied() == Some("1");
                let sframe = parts.get(1).copied() == Some("1");
                let epoch = parts
                    .get(2)
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(1)
                    .max(1);
                let _ = self.phase4.update_conv_e2ee(conv_id, |entry| {
                    entry.e2ee_enabled = enabled;
                    entry.sframe_enabled = sframe;
                    entry.sframe_epoch = epoch;
                });
                return enabled;
            }
        }
        false
    }

    async fn try_recover_from_local_db(
        &self,
        item: &proto::MessageItem,
        local_uid: &str,
    ) -> Option<String> {
        let existing = self.lookup_local_message(item).await?;
        if existing.revoked_at_ms.is_some() || metadata_has_e2ee_desync(&existing.metadata_json) {
            return None;
        }
        if item.edited_at_ms.max(0) > existing.edited_at_ms.unwrap_or(0).max(0) {
            return None;
        }
        if item.msg_type == proto::MessageType::Media as i32
            && let Some(restored) = reconstruct_e2ee_media_payload_json(
                &existing.metadata_json,
                existing.body_text.as_deref(),
            )
        {
            return Some(restored);
        }
        if let Some(body) = existing.body_text
            && !body.is_empty()
        {
            return Some(body);
        }
        if item.sender_id == local_uid {
            return Some(String::new());
        }
        None
    }

    async fn lookup_local_message(&self, item: &proto::MessageItem) -> Option<MessageRow> {
        if !item.server_msg_id.is_empty()
            && let Ok(Some(row)) = self
                .storage
                .reader()
                .get_message_by_server_id(&item.conversation_id, &item.server_msg_id)
                .await
        {
            return Some(row);
        }
        if !item.client_msg_id.is_empty()
            && let Ok(Some(row)) = self
                .storage
                .reader()
                .get_message_by_client_id(&item.conversation_id, &item.client_msg_id)
                .await
        {
            return Some(row);
        }
        None
    }
}

#[async_trait]
impl OutboxE2eeEncryptor for CoreE2eeSyncBridge {
    async fn is_e2ee_enabled(&self, conversation_id: &str) -> bool {
        self.is_conv_e2ee_enabled(conversation_id).await
    }

    async fn encrypt_for_wire(
        &self,
        conversation_id: &str,
        plaintext: &str,
    ) -> Result<Option<Vec<u8>>, TransportError> {
        if !self.is_conv_e2ee_enabled(conversation_id).await {
            return Ok(None);
        }
        let (local_uid, device_id) = self.identity_pair();
        ensure_persisted_e2ee_keys(
            &self.phase4,
            self.secret_store.as_ref(),
            &local_uid,
            &device_id,
        )
        .map_err(|_| {
            TransportError::new(TransportCode::Internal, "e2ee device keys unavailable")
        })?;

        let conv_cfg = self.phase4.get_conv_e2ee(conversation_id);
        let epoch = conv_cfg.sframe_epoch.max(1);
        let (encoded, newly_created_dist) = self
            .phase4
            .with_sender_keys(|store| {
                let (_, maybe_dist) = store.ensure_own_sender_key_for_epoch(
                    conversation_id,
                    &local_uid,
                    &device_id,
                    epoch,
                )?;
                let envelope =
                    store.encrypt_group_message(conversation_id, plaintext.as_bytes())?;
                Ok((envelope.encode_bytes()?, maybe_dist))
            })
            .map_err(|_| TransportError::new(TransportCode::Internal, "e2ee encrypt failed"))?;

        if let Some(dist) = newly_created_dist
            && self.http.current_access_token().is_some()
        {
            let _ = push_sender_key_distribution(
                &self.phase4,
                &self.http,
                &self.storage,
                conversation_id,
                &local_uid,
                &dist,
                true,
                conv_cfg.sframe_enabled,
            )
            .await;
        }
        Ok(Some(encoded))
    }
}

#[async_trait]
impl InboundE2eeDecryptor for CoreE2eeSyncBridge {
    async fn is_conversation_e2ee_enabled(&self, conversation_id: &str) -> bool {
        self.is_conv_e2ee_enabled(conversation_id).await
    }

    fn mark_desync(&self, conversation_id: &str, msg_id: &str) {
        record_desync_id(&self.phase4, conversation_id, msg_id);
    }

    async fn decrypt_incoming(&self, item: &proto::MessageItem) -> InboundDecryptResult {
        let (local_uid, device_id) = self.identity_pair();
        let msg_id = if item.server_msg_id.is_empty() {
            item.client_msg_id.clone()
        } else {
            item.server_msg_id.clone()
        };

        if let Some(recovered) = self.try_recover_from_local_db(item, &local_uid).await {
            clear_desync_id(&self.phase4, &item.conversation_id, &msg_id);
            return InboundDecryptResult::Plaintext(recovered);
        }

        let _ = ensure_persisted_e2ee_keys(
            &self.phase4,
            self.secret_store.as_ref(),
            &local_uid,
            &device_id,
        );
        let Ok(envelope) = E2eeCipherEnvelope::decode_bytes(&item.e2ee_ciphertext) else {
            record_desync_id(&self.phase4, &item.conversation_id, &msg_id);
            return InboundDecryptResult::Desync {
                reason: "MALFORMED_ENVELOPE".to_owned(),
            };
        };

        observe_sender_trust(&self.phase4, &self.http, item, &envelope).await;
        let outcome = self.decrypt_envelope(item, &envelope, &local_uid).await;
        self.finalize_decrypt_outcome(item, &envelope, &msg_id, outcome)
    }
}

impl CoreE2eeSyncBridge {
    async fn decrypt_envelope(
        &self,
        item: &proto::MessageItem,
        envelope: &E2eeCipherEnvelope,
        local_uid: &str,
    ) -> crate::e2ee::MessageDecryptOutcome {
        match envelope.scheme {
            E2eeCipherScheme::SenderKey => {
                decrypt_sender_key_envelope(
                    &self.phase4,
                    &self.http,
                    self.secret_store.as_ref(),
                    item,
                    envelope,
                    local_uid,
                )
                .await
            }
            E2eeCipherScheme::X3dhPreKey | E2eeCipherScheme::DoubleRatchet => {
                decrypt_ratchet_envelope(
                    &self.phase4,
                    self.secret_store.as_ref(),
                    item,
                    envelope,
                    local_uid,
                )
            }
        }
    }

    fn finalize_decrypt_outcome(
        &self,
        item: &proto::MessageItem,
        envelope: &E2eeCipherEnvelope,
        msg_id: &str,
        outcome: crate::e2ee::MessageDecryptOutcome,
    ) -> InboundDecryptResult {
        match outcome.into_utf8_text(
            &item.conversation_id,
            &item.sender_id,
            &envelope.sender_device_id,
        ) {
            Ok(redacted) => {
                clear_desync_id(&self.phase4, &item.conversation_id, msg_id);
                InboundDecryptResult::Plaintext(redacted.expose().clone())
            }
            Err(desync) => {
                record_desync_id(&self.phase4, &item.conversation_id, msg_id);
                InboundDecryptResult::Desync {
                    reason: format!("{:?}", desync.reason),
                }
            }
        }
    }
}

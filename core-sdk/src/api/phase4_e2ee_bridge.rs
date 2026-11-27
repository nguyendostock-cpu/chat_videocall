//! `OutboxE2eeEncryptor` + `InboundE2eeDecryptor` bridge connecting `Phase4RuntimeState`,
//! `GroupSenderKeyStore`, `DoubleRatchetSession`, and `IdentityTrustStore` into `OutboxDispatcher`
//! and `WatermarkSyncEngine` (`BLK-G3-P4-01`, `US-033`).

use std::fmt;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use chat_proto::v1 as proto;
use chrono::Utc;

use crate::e2ee::crypto::decode_b64_fixed;
use crate::e2ee::{
    DesyncReason, DoubleRatchetSession, E2eeCipherEnvelope, E2eeCipherScheme,
    MessageDecryptOutcome, RatchetSessionMeta, x3dh_respond,
};
use crate::secrets::SecretStore;
use crate::storage::LocalStorage;
use crate::sync::outbox::e2ee_media_meta::reconstruct_e2ee_media_payload_json;
use crate::sync::{InboundDecryptResult, InboundE2eeDecryptor, OutboxE2eeEncryptor};
use crate::transport::{CoreErrorCode as TransportCode, HttpClient, TransportError};

use super::phase4_e2ee_ops::decode_and_verify_device_bundle;
use super::phase4_e2ee_pipeline::{
    ensure_persisted_e2ee_keys, fetch_and_import_pending_sender_keys,
    observe_peer_bundle_key_change, persist_loaded_device_keys, push_sender_key_distribution,
};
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

    async fn observe_sender_trust(&self, item: &proto::MessageItem, envelope: &E2eeCipherEnvelope) {
        if let Some(ref x3dh) = envelope.x3dh
            && let (Ok(sign_pub), Ok(dh_pub)) = (
                decode_b64_fixed::<32>(&x3dh.initiator_id_sign_pub_b64),
                decode_b64_fixed::<32>(&x3dh.initiator_id_dh_pub_b64),
            )
        {
            let now_ms = Utc::now().timestamp_millis();
            let kc = self
                .phase4
                .with_trust_store(|trust| {
                    Ok(trust.observe_peer_identity(
                        &item.sender_id,
                        &envelope.sender_device_id,
                        sign_pub,
                        dh_pub,
                        now_ms,
                    ))
                })
                .ok()
                .flatten();
            if let Some(event) = kc {
                self.phase4
                    .record_conv_key_change(&item.conversation_id, event);
            }
            return;
        }
        if self.http.current_access_token().is_some()
            && let Ok(resp) = self
                .http
                .fetch_user_prekey_bundle(&item.sender_id, Some(&envelope.sender_device_id))
                .await
        {
            for dev in &resp.devices {
                if let Ok(bundle) = decode_and_verify_device_bundle(dev) {
                    observe_peer_bundle_key_change(
                        &self.phase4,
                        &item.conversation_id,
                        &item.sender_id,
                        &bundle,
                    );
                }
            }
        }
    }

    async fn decrypt_sender_key_envelope(
        &self,
        item: &proto::MessageItem,
        envelope: &E2eeCipherEnvelope,
        local_uid: &str,
        device_id: &str,
    ) -> MessageDecryptOutcome {
        if item.sender_id == local_uid
            && envelope.sender_device_id == device_id
            && !item.client_msg_id.is_empty()
            && let Ok(Some(existing)) = self
                .storage
                .reader()
                .get_message_by_client_id(&item.conversation_id, &item.client_msg_id)
                .await
            && !metadata_has_e2ee_desync(&existing.metadata_json)
        {
            let restored = reconstruct_e2ee_media_payload_json(
                &existing.metadata_json,
                existing.body_text.as_deref(),
            )
            .unwrap_or_else(|| existing.body_text.unwrap_or_default());
            return MessageDecryptOutcome::Decrypted(crate::e2ee::Redacted::new(
                restored.into_bytes(),
            ));
        }

        let first = self.phase4.with_sender_keys(|sk| {
            Ok(sk.decrypt_group_message(&item.conversation_id, &item.sender_id, envelope))
        });
        let Ok(outcome) = first else {
            return MessageDecryptOutcome::Desync(crate::e2ee::DecryptionDesync::rekey_required(
                &item.conversation_id,
                &item.sender_id,
                &envelope.sender_device_id,
                DesyncReason::SessionMissing,
            ));
        };

        if matches!(
            outcome,
            MessageDecryptOutcome::Desync(ref d) if d.reason == DesyncReason::SenderKeyMissing
        ) {
            let fetched = fetch_and_import_pending_sender_keys(
                &self.phase4,
                &self.http,
                self.secret_store.as_ref(),
                &item.conversation_id,
                local_uid,
            )
            .await;
            if fetched > 0
                && let Ok(retried) = self.phase4.with_sender_keys(|sk| {
                    Ok(sk.decrypt_group_message(&item.conversation_id, &item.sender_id, envelope))
                })
            {
                return retried;
            }
        }
        outcome
    }

    fn decrypt_ratchet_envelope(
        &self,
        item: &proto::MessageItem,
        envelope: &E2eeCipherEnvelope,
        local_uid: &str,
    ) -> MessageDecryptOutcome {
        let key = (
            item.conversation_id.clone(),
            item.sender_id.clone(),
            envelope.sender_device_id.clone(),
        );
        if envelope.scheme == E2eeCipherScheme::X3dhPreKey
            && let Some(ref x3dh_wire) = envelope.x3dh
        {
            let built = self.phase4.with_device_keys(|local_keys| {
                let x3dh_out = x3dh_respond(local_keys, x3dh_wire, envelope.opk_id)?;
                let meta = RatchetSessionMeta {
                    session_id: format!("dr:{}:{}:{}", key.0, key.1, key.2),
                    conversation_id: key.0.clone(),
                    local_device_id: local_keys.device_id().to_owned(),
                    peer_user_id: key.1.clone(),
                    peer_device_id: key.2.clone(),
                };
                let mut session = DoubleRatchetSession::init_responder(meta, x3dh_out);
                let res = session.decrypt(envelope);
                Ok((session, res))
            });
            if let Ok((session, res)) = built {
                if envelope.opk_id.is_some() {
                    let _ = persist_loaded_device_keys(
                        &self.phase4,
                        self.secret_store.as_ref(),
                        local_uid,
                    );
                }
                self.phase4.store_dr_session(key, session);
                return res;
            }
        }
        self.phase4.decrypt_with_dr_session(&key, envelope)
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
    async fn decrypt_incoming(&self, item: &proto::MessageItem) -> InboundDecryptResult {
        let (local_uid, device_id) = self.identity_pair();
        let _ = ensure_persisted_e2ee_keys(
            &self.phase4,
            self.secret_store.as_ref(),
            &local_uid,
            &device_id,
        );
        let msg_id = if item.server_msg_id.is_empty() {
            item.client_msg_id.clone()
        } else {
            item.server_msg_id.clone()
        };

        let Ok(envelope) = E2eeCipherEnvelope::decode_bytes(&item.e2ee_ciphertext) else {
            record_desync_id(&self.phase4, &item.conversation_id, &msg_id);
            return InboundDecryptResult::Desync {
                reason: "MALFORMED_ENVELOPE".to_owned(),
            };
        };

        self.observe_sender_trust(item, &envelope).await;

        let outcome = match envelope.scheme {
            E2eeCipherScheme::SenderKey => {
                self.decrypt_sender_key_envelope(item, &envelope, &local_uid, &device_id)
                    .await
            }
            E2eeCipherScheme::X3dhPreKey | E2eeCipherScheme::DoubleRatchet => {
                self.decrypt_ratchet_envelope(item, &envelope, &local_uid)
            }
        };

        match outcome.into_utf8_text(
            &item.conversation_id,
            &item.sender_id,
            &envelope.sender_device_id,
        ) {
            Ok(redacted) => {
                let _ = self
                    .phase4
                    .update_conv_e2ee(&item.conversation_id, |entry| {
                        entry.desync_message_ids.remove(&msg_id);
                    });
                InboundDecryptResult::Plaintext(redacted.expose().clone())
            }
            Err(desync) => {
                record_desync_id(&self.phase4, &item.conversation_id, &msg_id);
                InboundDecryptResult::Desync {
                    reason: format!("{:?}", desync.reason),
                }
            }
        }
    }
}

fn record_desync_id(phase4: &Phase4RuntimeState, conv_id: &str, msg_id: &str) {
    if !msg_id.is_empty() {
        let _ = phase4.update_conv_e2ee(conv_id, |entry| {
            entry.desync_message_ids.insert(msg_id.to_owned());
        });
    }
}

fn metadata_has_e2ee_desync(raw_json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw_json)
        .ok()
        .and_then(|v| v.get("e2ee_desync").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

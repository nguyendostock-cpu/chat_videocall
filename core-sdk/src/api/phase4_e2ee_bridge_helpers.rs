//! Helper routines for [`super::phase4_e2ee_bridge::CoreE2eeSyncBridge`]: peer trust
//! observation, Group Sender Key / Double Ratchet decryption, and desync ID state tracking.

use chat_proto::v1 as proto;
use chrono::Utc;

use crate::e2ee::crypto::decode_b64_fixed;
use crate::e2ee::{
    DesyncReason, DoubleRatchetSession, E2eeCipherEnvelope, E2eeCipherScheme,
    MessageDecryptOutcome, RatchetSessionMeta, x3dh_respond,
};
use crate::secrets::SecretStore;
use crate::transport::HttpClient;

use super::phase4_e2ee_ops::decode_and_verify_device_bundle;
use super::phase4_e2ee_pipeline::{
    fetch_and_import_pending_sender_keys, observe_peer_bundle_key_change,
    persist_loaded_device_keys,
};
use super::phase4_state::Phase4RuntimeState;

pub(super) async fn observe_sender_trust(
    phase4: &Phase4RuntimeState,
    http: &HttpClient,
    item: &proto::MessageItem,
    envelope: &E2eeCipherEnvelope,
) {
    if let Some(ref x3dh) = envelope.x3dh
        && let (Ok(sign_pub), Ok(dh_pub)) = (
            decode_b64_fixed::<32>(&x3dh.initiator_id_sign_pub_b64),
            decode_b64_fixed::<32>(&x3dh.initiator_id_dh_pub_b64),
        )
    {
        let now_ms = Utc::now().timestamp_millis();
        let kc = phase4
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
            phase4.record_conv_key_change(&item.conversation_id, event);
        }
        return;
    }
    if http.current_access_token().is_some()
        && let Ok(resp) = http
            .fetch_user_prekey_bundle(&item.sender_id, Some(&envelope.sender_device_id))
            .await
    {
        for dev in &resp.devices {
            if let Ok(bundle) = decode_and_verify_device_bundle(dev) {
                observe_peer_bundle_key_change(
                    phase4,
                    &item.conversation_id,
                    &item.sender_id,
                    &bundle,
                );
            }
        }
    }
}

pub(super) async fn decrypt_sender_key_envelope(
    phase4: &Phase4RuntimeState,
    http: &HttpClient,
    secret_store: &dyn SecretStore,
    item: &proto::MessageItem,
    envelope: &E2eeCipherEnvelope,
    local_uid: &str,
) -> MessageDecryptOutcome {
    let first = phase4.with_sender_keys(|sk| {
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
            phase4,
            http,
            secret_store,
            &item.conversation_id,
            local_uid,
        )
        .await;
        if fetched > 0
            && let Ok(retried) = phase4.with_sender_keys(|sk| {
                Ok(sk.decrypt_group_message(&item.conversation_id, &item.sender_id, envelope))
            })
        {
            return retried;
        }
    }
    outcome
}

pub(super) fn decrypt_ratchet_envelope(
    phase4: &Phase4RuntimeState,
    secret_store: &dyn SecretStore,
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
        let built = phase4.with_device_keys(|local_keys| {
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
                let _ = persist_loaded_device_keys(phase4, secret_store, local_uid);
            }
            phase4.store_dr_session(key, session);
            return res;
        }
    }
    phase4.decrypt_with_dr_session(&key, envelope)
}

pub(super) fn record_desync_id(phase4: &Phase4RuntimeState, conv_id: &str, msg_id: &str) {
    if !msg_id.is_empty() {
        let _ = phase4.update_conv_e2ee(conv_id, |entry| {
            entry.desync_message_ids.insert(msg_id.to_owned());
        });
    }
}

pub(super) fn clear_desync_id(phase4: &Phase4RuntimeState, conv_id: &str, msg_id: &str) {
    if !msg_id.is_empty() {
        let _ = phase4.update_conv_e2ee(conv_id, |entry| {
            entry.desync_message_ids.remove(msg_id);
        });
    }
}

pub(super) fn metadata_has_e2ee_desync(raw_json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw_json)
        .ok()
        .and_then(|v| v.get("e2ee_desync").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

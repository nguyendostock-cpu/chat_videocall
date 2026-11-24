//! Group `SenderKey` distribution, pending key fetch/import, and peer bundle key-change
//! observation (`BLK-G3-P4-01`, `US-033`).

use chrono::Utc;
use uuid::Uuid;

use crate::e2ee::crypto::{decode_b64_vec, encode_b64};
use crate::e2ee::{
    DoubleRatchetSession, E2eeCipherEnvelope, E2eeCipherScheme, MessageDecryptOutcome,
    PreKeyBundle, RatchetSessionMeta, SenderKeyDistribution, x3dh_initiate, x3dh_respond,
};
use crate::secrets::SecretStore;
use crate::storage::LocalStorage;
use crate::transport::{
    DistributeSenderKeysRequest, HttpClient, ReceivedSenderKeyDistribution,
    SenderKeyDistributionItem,
};

use super::error::{CoreError, CoreErrorCode};
use super::phase4_e2ee_ops::decode_and_verify_device_bundle;
use super::phase4_e2ee_pipeline::{
    ensure_persisted_e2ee_keys, persist_loaded_device_keys, resolve_e2ee_identity,
    sync_e2ee_prekey_bundle,
};
use super::phase4_state::Phase4RuntimeState;
use super::runtime::CoreRuntime;

/// Ensures an own `SenderKeyState` exists for `conv_id`, uploads our `PreKeyBundle`, and
/// distributes the encrypted `SenderKeyDistribution` to room members when online (`BLK-G3-P4-01`).
pub(super) async fn distribute_conversation_sender_keys(
    rt: &CoreRuntime,
    conv_id: &str,
    enable_e2ee: bool,
    enable_sframe: bool,
    epoch: u32,
) -> Result<(), CoreError> {
    let (local_uid, device_id) = resolve_e2ee_identity(rt);
    ensure_persisted_e2ee_keys(rt.phase4(), rt.secret_store(), &local_uid, &device_id)?;

    let dist = rt.phase4().with_sender_keys(|store| {
        let (_, maybe_new) =
            store.ensure_own_sender_key_for_epoch(conv_id, &local_uid, &device_id, epoch.max(1))?;
        let active = match maybe_new {
            Some(d) => d,
            None => store
                .export_own_distribution(conv_id)
                .ok_or_else(|| CoreError::from_code(CoreErrorCode::Internal))?,
        };
        Ok(active)
    })?;

    if rt.http().current_access_token().is_none() || rt.http().current_device_id().is_none() {
        return Ok(());
    }
    let _ = sync_e2ee_prekey_bundle(rt).await;
    push_sender_key_distribution(
        rt.phase4(),
        rt.http(),
        rt.storage(),
        conv_id,
        &local_uid,
        &dist,
        enable_e2ee,
        enable_sframe,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn push_sender_key_distribution(
    phase4: &Phase4RuntimeState,
    http: &HttpClient,
    storage: &LocalStorage,
    conv_id: &str,
    local_uid: &str,
    dist: &SenderKeyDistribution,
    enable_e2ee: bool,
    enable_sframe: bool,
) -> Result<(), CoreError> {
    let raw_dist = dist.to_bytes()?;
    let mut items =
        collect_peer_distribution_items(phase4, http, storage, conv_id, local_uid, &raw_dist).await;
    if items.is_empty()
        && let Ok(self_bundle) = phase4.with_device_keys(|s| Ok(s.export_prekey_bundle(false)))
        && let Ok(sealed_b64) =
            seal_distribution_for_bundle(phase4, conv_id, local_uid, &self_bundle, &raw_dist)
    {
        items.push(SenderKeyDistributionItem {
            recipient_user_id: local_uid.to_owned(),
            recipient_device_id: self_bundle.device_id,
            encrypted_sender_key_b64: sealed_b64,
        });
    }
    if items.is_empty() {
        return Ok(());
    }

    let req = DistributeSenderKeysRequest {
        key_generation: dist.key_generation,
        sframe_epoch: dist.sframe_epoch,
        enable_e2ee,
        enable_sframe,
        distributions: items,
    };
    let idem = Uuid::now_v7().to_string();
    let _ = http.distribute_sender_keys(conv_id, &req, &idem).await?;
    Ok(())
}

async fn collect_peer_distribution_items(
    phase4: &Phase4RuntimeState,
    http: &HttpClient,
    storage: &LocalStorage,
    conv_id: &str,
    local_uid: &str,
    raw_dist: &[u8],
) -> Vec<SenderKeyDistributionItem> {
    let members = storage
        .reader()
        .get_conversation_members(conv_id)
        .await
        .unwrap_or_default();
    let mut recipient_uids: Vec<String> = members.into_iter().map(|m| m.user_id).collect();
    if !recipient_uids.iter().any(|u| u == local_uid) && local_uid != "self" {
        recipient_uids.push(local_uid.to_owned());
    }
    let mut items = Vec::new();
    for uid in recipient_uids {
        let Ok(resp) = http.fetch_user_prekey_bundle(&uid, None).await else {
            continue;
        };
        for dev in &resp.devices {
            if let Ok(bundle) = decode_and_verify_device_bundle(dev) {
                observe_peer_bundle_key_change(phase4, conv_id, &uid, &bundle);
                if let Ok(sealed_b64) =
                    seal_distribution_for_bundle(phase4, conv_id, &uid, &bundle, raw_dist)
                {
                    items.push(SenderKeyDistributionItem {
                        recipient_user_id: uid.clone(),
                        recipient_device_id: bundle.device_id,
                        encrypted_sender_key_b64: sealed_b64,
                    });
                }
            }
        }
    }
    items
}

fn seal_distribution_for_bundle(
    phase4: &Phase4RuntimeState,
    conv_id: &str,
    peer_uid: &str,
    bundle: &PreKeyBundle,
    dist_bytes: &[u8],
) -> Result<String, CoreError> {
    let envelope_bytes = phase4.with_device_keys(|local_keys| {
        let x3dh_out = x3dh_initiate(local_keys, bundle)?;
        let meta = RatchetSessionMeta {
            session_id: format!("skd:{conv_id}:{peer_uid}:{}", bundle.device_id),
            conversation_id: conv_id.to_owned(),
            local_device_id: local_keys.device_id().to_owned(),
            peer_user_id: peer_uid.to_owned(),
            peer_device_id: bundle.device_id.clone(),
        };
        let mut session = DoubleRatchetSession::init_initiator(meta, x3dh_out)?;
        let env = session.encrypt(dist_bytes)?;
        Ok(env.encode_bytes()?)
    })?;
    Ok(encode_b64(&envelope_bytes))
}

/// Fetches pending encrypted Sender Keys from server, decrypts each via `X3DH`+`DoubleRatchet`,
/// and imports them into [`crate::e2ee::GroupSenderKeyStore`].
pub(super) async fn fetch_and_import_pending_sender_keys(
    phase4: &Phase4RuntimeState,
    http: &HttpClient,
    secret_store: &dyn SecretStore,
    conv_id: &str,
    local_uid: &str,
) -> usize {
    if http.current_access_token().is_none() {
        return 0;
    }
    let Ok(resp) = http.fetch_sender_keys(conv_id, None, Some(200)).await else {
        return 0;
    };
    let mut imported = 0_usize;
    let mut opk_consumed = false;
    for rec in &resp.distributions {
        if let Some(used_opk) = try_import_received_distribution(phase4, conv_id, rec) {
            imported = imported.saturating_add(1);
            opk_consumed |= used_opk;
        }
    }
    if opk_consumed {
        let _ = persist_loaded_device_keys(phase4, secret_store, local_uid);
    }
    imported
}

fn try_import_received_distribution(
    phase4: &Phase4RuntimeState,
    conv_id: &str,
    rec: &ReceivedSenderKeyDistribution,
) -> Option<bool> {
    let raw_env = decode_b64_vec(&rec.encrypted_sender_key_b64).ok()?;
    let env = E2eeCipherEnvelope::decode_bytes(&raw_env).ok()?;
    if env.scheme != E2eeCipherScheme::X3dhPreKey {
        return None;
    }
    let x3dh_wire = env.x3dh.as_ref()?;
    let outcome = phase4
        .with_device_keys(|local_keys| {
            let x3dh_out = x3dh_respond(local_keys, x3dh_wire, env.opk_id)?;
            let meta = RatchetSessionMeta {
                session_id: format!(
                    "skd-rx:{conv_id}:{}:{}",
                    rec.sender_user_id, rec.sender_device_id
                ),
                conversation_id: conv_id.to_owned(),
                local_device_id: local_keys.device_id().to_owned(),
                peer_user_id: rec.sender_user_id.clone(),
                peer_device_id: rec.sender_device_id.clone(),
            };
            let mut session = DoubleRatchetSession::init_responder(meta, x3dh_out);
            Ok(session.decrypt(&env))
        })
        .ok()?;
    let MessageDecryptOutcome::Decrypted(plain) = outcome else {
        return None;
    };
    let dist = SenderKeyDistribution::from_bytes(plain.expose()).ok()?;
    phase4
        .with_sender_keys(|sk| Ok(sk.import_distribution(&dist)?))
        .ok()?;
    Some(env.opk_id.is_some())
}

/// Observes a verified peer [`PreKeyBundle`] in `IdentityTrustStore`, recording any key change
/// into `Phase4RuntimeState` for `conv_id`.
pub(super) fn observe_peer_bundle_key_change(
    phase4: &Phase4RuntimeState,
    conv_id: &str,
    peer_user_id: &str,
    bundle: &PreKeyBundle,
) {
    let now_ms = Utc::now().timestamp_millis();
    let maybe_change = phase4
        .with_trust_store(|trust| {
            Ok(trust.observe_peer_identity(
                peer_user_id,
                &bundle.device_id,
                bundle.identity_sign_pub,
                bundle.identity_dh_pub,
                now_ms,
            ))
        })
        .ok()
        .flatten();
    if let Some(kc) = maybe_change {
        phase4.record_conv_key_change(conv_id, kc);
    }
}

//! Persisted E2EE `DeviceKeyStore` (`SecretStore` keyed by `(user_id, device_id)`) and
//! real HTTP `PreKeyBundle` upload synchronization (`BLK-G3-P4-01`, `US-033`).

use std::sync::Arc;

use tracing::debug;

use crate::e2ee::DeviceKeyStore;
use crate::e2ee::crypto::encode_b64;
use crate::secrets::{SecretStore, SecretString};
use crate::transport::{OneTimePrekeyDto, SignedPrekeyDto, UploadPrekeyBundleRequest};

use super::error::CoreError;
pub(super) use super::phase4_e2ee_sender_keys::{
    distribute_conversation_sender_keys, fetch_and_import_pending_sender_keys,
    observe_peer_bundle_key_change, push_sender_key_distribution,
};
use super::phase4_state::Phase4RuntimeState;
use super::runtime::CoreRuntime;

const DEFAULT_OPK_INITIAL_COUNT: usize = 20;
const MAX_OPK_UPLOAD_COUNT: usize = 100;

/// Resolves the canonical `(user_id, device_id)` identity for E2EE key storage.
#[must_use]
pub(super) fn resolve_e2ee_identity(rt: &CoreRuntime) -> (String, String) {
    let uid = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    let did = rt
        .http()
        .current_device_id()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| "local-device".to_owned());
    (uid, did)
}

#[must_use]
pub(super) fn device_keys_secret_slot(user_id: &str, device_id: &str) -> String {
    format!("e2ee_device_keys:{user_id}:{device_id}")
}

/// Ensures local `DeviceKeyStore` & `IdentityTrustStore` are loaded from `SecretStore` for
/// `(user_id, device_id)` (or freshly generated + persisted on first run) so restarts preserve keys.
pub(super) fn ensure_persisted_e2ee_keys(
    phase4: &Phase4RuntimeState,
    secret_store: &dyn SecretStore,
    user_id: &str,
    device_id: &str,
) -> Result<(), CoreError> {
    if phase4.has_matching_e2ee_identity(user_id, device_id) {
        return Ok(());
    }
    let slot = device_keys_secret_slot(user_id, device_id);
    let restored = secret_store
        .get_secret(&slot)
        .ok()
        .flatten()
        .and_then(|s| DeviceKeyStore::from_secret_json(s.expose()).ok())
        .filter(|store| store.device_id() == device_id);

    let store = if let Some(existing) = restored {
        existing
    } else {
        let fresh = DeviceKeyStore::generate(device_id, DEFAULT_OPK_INITIAL_COUNT)?;
        persist_device_key_store(secret_store, user_id, &fresh);
        fresh
    };
    phase4.install_e2ee_device_keys(user_id, store)
}

/// Persists the currently loaded `DeviceKeyStore` into `SecretStore` for `(user_id, device_id)`.
pub(super) fn persist_loaded_device_keys(
    phase4: &Phase4RuntimeState,
    secret_store: &dyn SecretStore,
    user_id: &str,
) -> Result<(), CoreError> {
    let serialized = phase4.with_device_keys(|store| {
        let json = store.to_secret_json()?;
        Ok((store.device_id().to_owned(), json))
    })?;
    let slot = device_keys_secret_slot(user_id, &serialized.0);
    let _ = secret_store.set_secret(&slot, &SecretString::new(serialized.1));
    Ok(())
}

fn persist_device_key_store(secret_store: &dyn SecretStore, user_id: &str, store: &DeviceKeyStore) {
    if let Ok(json) = store.to_secret_json() {
        let slot = device_keys_secret_slot(user_id, store.device_id());
        let _ = secret_store.set_secret(&slot, &SecretString::new(json));
    }
}

/// Uploads the local device's signed `PreKeyBundle` & OPKs to `PUT /api/v1/e2ee/keys/prekey-bundle`
/// whenever an authenticated session token and real `device_id` are present (`BLK-G3-P4-01`).
pub(super) async fn sync_e2ee_prekey_bundle(rt: &CoreRuntime) -> Result<bool, CoreError> {
    let Some(device_id) = rt
        .http()
        .current_device_id()
        .filter(|d| !d.trim().is_empty())
    else {
        return Ok(false);
    };
    if rt.http().current_access_token().is_none() {
        return Ok(false);
    }
    let user_id = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    ensure_persisted_e2ee_keys(rt.phase4(), rt.secret_store(), &user_id, &device_id)?;
    let req = build_upload_prekey_request(rt.phase4())?;
    let _resp = rt.http().upload_prekey_bundle(&req).await?;
    Ok(true)
}

/// Spawns a non-blocking background `PreKeyBundle` sync (used by sync FRB calls and auth flows).
pub(super) fn spawn_sync_e2ee_prekey_bundle(rt: &Arc<CoreRuntime>) {
    if rt.http().current_access_token().is_none() || rt.http().current_device_id().is_none() {
        return;
    }
    let rt_bg = Arc::clone(rt);
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async move {
            if let Err(err) = sync_e2ee_prekey_bundle(&rt_bg).await {
                debug!(
                    target: "core_sdk::api::phase4_e2ee_pipeline",
                    error_code = ?err.code,
                    "background PreKeyBundle sync deferred"
                );
            }
        });
    }
}

fn build_upload_prekey_request(
    phase4: &Phase4RuntimeState,
) -> Result<UploadPrekeyBundleRequest, CoreError> {
    phase4.with_device_keys(|store| {
        let bundle = store.export_prekey_bundle(false);
        let opks = store
            .one_time_prekeys_public(MAX_OPK_UPLOAD_COUNT)
            .into_iter()
            .map(|opk| OneTimePrekeyDto {
                key_id: opk.key_id,
                public_key_b64: encode_b64(&opk.public_key),
            })
            .collect();
        Ok(UploadPrekeyBundleRequest {
            identity_key_pub_b64: encode_b64(&bundle.identity_sign_pub),
            identity_dh_pub_b64: encode_b64(&bundle.identity_dh_pub),
            registration_id: bundle.registration_id,
            signed_prekey: SignedPrekeyDto {
                key_id: bundle.signed_prekey.key_id,
                public_key_b64: encode_b64(&bundle.signed_prekey.public_key),
                signature_b64: encode_b64(&bundle.signed_prekey.signature),
            },
            one_time_prekeys: opks,
        })
    })
}

//! Internal helper routines for `phase4_e2ee.rs`: real HTTP `PreKeyBundle` verification,
//! Safety Number lookup, `local_meta` hydration, fail-closed iOS NSE spool key lookup,
//! and sandboxed spool path validation (`SEC-G4-H01`, `SEC-G4-M01`).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use chrono::Utc;
use rusqlite::params;
use zeroize::Zeroize as _;

use crate::e2ee::crypto::decode_b64_fixed;
use crate::e2ee::{
    PeerIdentityRecord, PeerIdentityTrustStatus, PreKeyBundle, SecretKey32, SignedPreKeyPublic,
};
use crate::transport::DevicePrekeyBundleDto;

use super::dto_phase4::{ConversationE2eeStatusDto, E2eeKeyChangeNoticeDto, SafetyNumberDto};
use super::error::{CoreError, CoreErrorCode};
use super::phase4_state::KEY_IOS_NSE_SPOOL_HEX;
use super::runtime::CoreRuntime;

const SPOOL_SUBDIR_NAME: &str = "ios_nse_spool";

const SQL_LIST_PERSISTED_DESYNC_IDS: &str = r"
SELECT COALESCE(NULLIF(server_msg_id, ''), client_msg_id)
FROM messages
WHERE conversation_id = ?1
  AND revoked_at_ms IS NULL
  AND (
      send_status = 'E2EE_DESYNC'
      OR COALESCE(json_extract(metadata_json, '$.e2ee_desync'), 0) = 1
  )
";

pub(super) async fn hydrate_conv_e2ee_meta(rt: &CoreRuntime, conv_id: &str) {
    let meta_key = format!("e2ee_conv:{conv_id}");
    let Ok(Some(raw)) = rt.storage().reader().get_local_meta(&meta_key).await else {
        return;
    };
    let parts: Vec<&str> = raw.split(':').collect();
    if parts.len() == 3 {
        let enabled = parts.first().copied() == Some("1");
        let sframe = parts.get(1).copied() == Some("1");
        let epoch = parts
            .get(2)
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1);
        let _ = rt.phase4().update_conv_e2ee(conv_id, |entry| {
            entry.e2ee_enabled = enabled;
            entry.sframe_enabled = sframe;
            entry.sframe_epoch = epoch;
        });
    }
}

pub(super) async fn build_conversation_status(
    rt: &CoreRuntime,
    conv_id: &str,
) -> Result<ConversationE2eeStatusDto, CoreError> {
    let state = rt.phase4().get_conv_e2ee(conv_id);
    let local_uid = rt.current_user_id().unwrap_or_default();
    let members = rt
        .storage()
        .reader()
        .get_conversation_members(conv_id)
        .await
        .unwrap_or_default();

    let mut safety_numbers = Vec::new();
    for member in members {
        if member.user_id != local_uid
            && let Ok(sn) = resolve_peer_safety_number(rt, &member.user_id).await
        {
            safety_numbers.push(sn);
        }
    }

    let mut active_key_changes = Vec::with_capacity(state.key_changes.len());
    for kc in &state.key_changes {
        let (display_name, username) = lookup_user_labels(rt, &kc.peer_user_id).await;
        active_key_changes.push(E2eeKeyChangeNoticeDto {
            conversation_id: conv_id.to_owned(),
            peer_user_id: kc.peer_user_id.clone(),
            peer_display_name: display_name,
            peer_username: username,
            detected_at_ms: kc.detected_at_ms,
            new_fingerprint_hex: kc.new_fingerprint_hex.clone(),
        });
    }

    let mut desync_set: BTreeSet<String> = state.desync_message_ids.into_iter().collect();
    let persisted_desyncs = load_persisted_desync_ids(rt, conv_id).await;
    desync_set.extend(persisted_desyncs);
    let desync_message_ids: Vec<String> = desync_set.into_iter().collect();
    Ok(ConversationE2eeStatusDto {
        conversation_id: conv_id.to_owned(),
        e2ee_enabled: state.e2ee_enabled,
        sframe_enabled: state.sframe_enabled,
        current_sframe_epoch: state.sframe_epoch,
        has_unacked_key_change: !active_key_changes.is_empty(),
        has_desynced_sessions: !desync_message_ids.is_empty(),
        safety_numbers,
        active_key_changes,
        desync_message_ids,
    })
}

async fn load_persisted_desync_ids(rt: &CoreRuntime, conv_id: &str) -> Vec<String> {
    let cid = conv_id.to_owned();
    rt.storage()
        .reader()
        .execute(move |conn| {
            let mut stmt = conn.prepare_cached(SQL_LIST_PERSISTED_DESYNC_IDS)?;
            let mut ids = Vec::new();
            for row in stmt.query_map(params![cid], |r| r.get::<_, String>(0))? {
                let id = row?;
                if !id.trim().is_empty() {
                    ids.push(id);
                }
            }
            Ok(ids)
        })
        .await
        .unwrap_or_default()
}

pub(super) async fn resolve_peer_safety_number(
    rt: &CoreRuntime,
    peer_user_id: &str,
) -> Result<SafetyNumberDto, CoreError> {
    let (dto, _) = resolve_peer_safety_number_with_device(rt, peer_user_id).await?;
    Ok(dto)
}

/// Resolves a peer's 60-digit Safety Number strictly from verified real identity keys (`SEC-G4-H01`).
///
/// Checks `IdentityTrustStore` first; if absent, fetches the peer's real `PreKeyBundle` over
/// `rt.http()`, strictly verifies the Ed25519 Signed `PreKey` signature (`verify_strict`), and
/// records the identity via TOFU. Fails closed on missing bundles, HTTP errors, or invalid SPK
/// signatures — never synthesizes fake deterministic peer keys.
pub(super) async fn resolve_peer_safety_number_with_device(
    rt: &CoreRuntime,
    peer_user_id: &str,
) -> Result<(SafetyNumberDto, String), CoreError> {
    let cached = rt
        .phase4()
        .with_trust_store(|trust| Ok(trust.get_first_peer_for_user(peer_user_id).cloned()))?;

    let record = match cached {
        Some(existing) => existing,
        None => fetch_and_observe_peer_identity(rt, peer_user_id).await?,
    };

    let (display_name, username) = lookup_user_labels(rt, peer_user_id).await;
    let trust_status = match record.trust_status {
        PeerIdentityTrustStatus::Tofu => "UNVERIFIED",
        PeerIdentityTrustStatus::Verified => "VERIFIED",
        PeerIdentityTrustStatus::KeyChangedUnacked => "KEY_CHANGED",
    };

    let dto = SafetyNumberDto {
        peer_user_id: peer_user_id.to_owned(),
        peer_display_name: display_name,
        peer_username: username,
        numeric_60_digits: record.safety_number.numeric_60_digits,
        fingerprint_hex: record.safety_number.fingerprint_hex,
        trust_status: trust_status.to_owned(),
        is_verified: record.trust_status == PeerIdentityTrustStatus::Verified,
        verified_at_ms: record.verified_at_ms,
    };
    Ok((dto, record.peer_device_id))
}

/// Resolves the 32-byte iOS NSE spool AEAD key strictly from `SecretStore` or an unlocked local
/// DB master key — fails closed (`Unauthenticated`) if neither is present (`SEC-G4-M01`).
pub(super) fn resolve_ios_nse_spool_key(rt: &CoreRuntime) -> Result<SecretKey32, CoreError> {
    if let Ok(Some(secret)) = rt.read_secret(KEY_IOS_NSE_SPOOL_HEX)
        && !secret.expose().trim().is_empty()
    {
        return parse_hex_secret_key32(secret.expose());
    }
    if let Some(db_key) = rt.phase4().db_key_hex()
        && !db_key.expose().trim().is_empty()
    {
        return parse_hex_secret_key32(db_key.expose());
    }
    Err(CoreError::from_code(CoreErrorCode::Unauthenticated))
}

/// Validates that `requested` resolves strictly inside the `db_dir_path` sandbox with zero
/// `Component::ParentDir` (`..`) segments or symlinks (`SEC-G4-M01`).
pub(super) fn resolve_sandboxed_spool_dir(
    db_dir_path: &str,
    requested: Option<&str>,
) -> Result<PathBuf, CoreError> {
    let base_dir = PathBuf::from(db_dir_path);
    let canon_base = fs::canonicalize(&base_dir)
        .map_err(|_| CoreError::invalid_input("error.common.invalid_input"))?;

    let trimmed = requested.map(str::trim).filter(|s| !s.is_empty());
    let Some(raw) = trimmed else {
        return Ok(canon_base.join(SPOOL_SUBDIR_NAME));
    };
    if raw.contains('\0') {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let raw_path = Path::new(raw);
    if raw_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let candidate = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else {
        base_dir.join(raw_path)
    };
    verify_contained_in_sandbox(&canon_base, &candidate)
}

async fn fetch_and_observe_peer_identity(
    rt: &CoreRuntime,
    peer_user_id: &str,
) -> Result<PeerIdentityRecord, CoreError> {
    let resp = rt
        .http()
        .fetch_user_prekey_bundle(peer_user_id, None)
        .await?;
    let device = resp
        .devices
        .first()
        .ok_or_else(|| CoreError::from_code(CoreErrorCode::NotFound))?;
    let bundle = decode_and_verify_device_bundle(device)?;
    let now_ms = Utc::now().timestamp_millis();

    rt.phase4().with_trust_store(|trust| {
        let _ = trust.observe_peer_identity(
            peer_user_id,
            &bundle.device_id,
            bundle.identity_sign_pub,
            bundle.identity_dh_pub,
            now_ms,
        );
        trust
            .get_peer(peer_user_id, &bundle.device_id)
            .cloned()
            .ok_or_else(|| CoreError::from_code(CoreErrorCode::NotFound))
    })
}

pub(super) fn decode_and_verify_device_bundle(
    dto: &DevicePrekeyBundleDto,
) -> Result<PreKeyBundle, CoreError> {
    let device_id = dto.device_id.trim();
    if device_id.is_empty() || dto.registration_id == 0 {
        return Err(CoreError::invalid_input(
            "error.e2ee.invalid_prekey_signature",
        ));
    }
    let identity_sign_pub = decode_b64_fixed::<32>(&dto.identity_key_pub_b64)
        .map_err(|_| CoreError::invalid_input("error.e2ee.invalid_prekey_signature"))?;
    let identity_dh_pub = decode_b64_fixed::<32>(&dto.identity_dh_pub_b64)
        .map_err(|_| CoreError::invalid_input("error.e2ee.invalid_prekey_signature"))?;
    let spk_pub = decode_b64_fixed::<32>(&dto.signed_prekey.public_key_b64)
        .map_err(|_| CoreError::invalid_input("error.e2ee.invalid_prekey_signature"))?;
    let spk_sig = decode_b64_fixed::<64>(&dto.signed_prekey.signature_b64)
        .map_err(|_| CoreError::invalid_input("error.e2ee.invalid_prekey_signature"))?;
    if identity_dh_pub.iter().all(|&b| b == 0) || spk_pub.iter().all(|&b| b == 0) {
        return Err(CoreError::invalid_input(
            "error.e2ee.invalid_prekey_signature",
        ));
    }

    let bundle = PreKeyBundle {
        device_id: device_id.to_owned(),
        registration_id: dto.registration_id,
        identity_sign_pub,
        identity_dh_pub,
        identity_key_version: dto.identity_key_version,
        signed_prekey: SignedPreKeyPublic {
            key_id: dto.signed_prekey.key_id,
            public_key: spk_pub,
            signature: spk_sig,
        },
        one_time_prekey: None,
    };
    bundle
        .verify_signature()
        .map_err(|_| CoreError::invalid_input("error.e2ee.invalid_prekey_signature"))?;
    Ok(bundle)
}

fn verify_contained_in_sandbox(canon_base: &Path, candidate: &Path) -> Result<PathBuf, CoreError> {
    if let Ok(meta) = fs::symlink_metadata(candidate) {
        if meta.file_type().is_symlink() {
            return Err(CoreError::invalid_input("error.common.invalid_input"));
        }
        let canon_cand = fs::canonicalize(candidate)
            .map_err(|_| CoreError::invalid_input("error.common.invalid_input"))?;
        if !canon_cand.starts_with(canon_base) {
            return Err(CoreError::invalid_input("error.common.invalid_input"));
        }
        return Ok(canon_cand);
    }

    let mut existing_ancestor = candidate.to_path_buf();
    let mut tail = Vec::new();
    while !existing_ancestor.exists() {
        let Some(name) = existing_ancestor.file_name() else {
            return Err(CoreError::invalid_input("error.common.invalid_input"));
        };
        tail.push(name.to_os_string());
        if !existing_ancestor.pop() {
            return Err(CoreError::invalid_input("error.common.invalid_input"));
        }
    }
    let canon_ancestor = fs::canonicalize(&existing_ancestor)
        .map_err(|_| CoreError::invalid_input("error.common.invalid_input"))?;
    if !canon_ancestor.starts_with(canon_base) {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let mut resolved = canon_ancestor;
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

async fn lookup_user_labels(rt: &CoreRuntime, user_id: &str) -> (String, String) {
    if let Ok(Some(user)) = rt.storage().reader().get_user_cache(user_id).await {
        return (user.display_name, user.username);
    }
    (user_id.to_owned(), user_id.to_owned())
}

fn parse_hex_secret_key32(raw: &str) -> Result<SecretKey32, CoreError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let mut bytes =
        hex::decode(trimmed).map_err(|_| CoreError::invalid_input("error.common.invalid_input"))?;
    let mut arr = [0_u8; 32];
    if bytes.len() != 32 {
        bytes.zeroize();
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    arr.copy_from_slice(&bytes);
    bytes.zeroize();
    let key = SecretKey32::from_bytes(arr);
    arr.zeroize();
    Ok(key)
}

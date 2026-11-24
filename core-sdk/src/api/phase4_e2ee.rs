//! Phase 4 E2EE (`X3DH` + `Double Ratchet` + `Sender Keys`), 60-digit Safety Number,
//! Key Change, Decryption Desync recovery, `SFrame`, and `ingest_ios_nse_spool` FRB v2 APIs (`US-033`).
// FRB v2 requires owned parameters at the FFI boundary.
#![allow(clippy::needless_pass_by_value)]

use chrono::Utc;

use crate::e2ee::ingest_ios_nse_spool_into_writer;

use super::dto_phase4::{
    ConversationE2eeStatusDto, E2eeDeviceKeysStatusDto, NseSpoolIngestReportDto, SafetyNumberDto,
    SframeKeyMaterialDto,
};
use super::error::CoreError;
use super::phase4_e2ee_ops::{
    build_conversation_status, hydrate_conv_e2ee_meta, resolve_ios_nse_spool_key,
    resolve_peer_safety_number, resolve_peer_safety_number_with_device,
    resolve_sandboxed_spool_dir,
};
use super::runtime::get_runtime;

/// Generates/initializes local E2EE Identity, Signed `PreKey`, and One-Time `PreKeys` (`OsRng`).
pub fn e2ee_initialize_device_keys(
    one_time_prekey_count: u32,
) -> Result<E2eeDeviceKeysStatusDto, CoreError> {
    let rt = get_runtime()?;
    let local_uid = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    rt.phase4().ensure_e2ee_initialized(&local_uid)?;

    let desired = usize::try_from(one_time_prekey_count.clamp(1, 100)).unwrap_or(20);
    let (signed_prekey_id, available_opks) = rt.phase4().with_device_keys(|store| {
        if store.available_one_time_prekeys() < desired {
            let missing = desired.saturating_sub(store.available_one_time_prekeys());
            let _ = store.replenish_one_time_prekeys(missing)?;
        }
        Ok((
            store.signed_prekey().key_id,
            u32::try_from(store.available_one_time_prekeys()).unwrap_or(0),
        ))
    })?;

    Ok(E2eeDeviceKeysStatusDto {
        device_id: rt
            .http()
            .current_device_id()
            .unwrap_or_else(|| "local-device".to_owned()),
        identity_key_version: 1,
        signed_prekey_id,
        available_one_time_prekeys: available_opks,
    })
}

/// Enables or disables E2EE (and optional `SFrame` media encryption) for a conversation (`US-033`).
pub async fn e2ee_set_conversation_enabled(
    conv_id: String,
    enabled: bool,
    enable_sframe: bool,
) -> Result<ConversationE2eeStatusDto, CoreError> {
    if conv_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let local_uid = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    rt.phase4().ensure_e2ee_initialized(&local_uid)?;

    let effective_sframe = enabled && enable_sframe;
    let state = rt.phase4().update_conv_e2ee(&conv_id, |entry| {
        entry.e2ee_enabled = enabled;
        entry.sframe_enabled = effective_sframe;
        if enabled && entry.sframe_epoch == 0 {
            entry.sframe_epoch = 1;
        }
    });

    let meta_key = format!("e2ee_conv:{conv_id}");
    let meta_val = format!(
        "{}:{}:{}",
        u8::from(state.e2ee_enabled),
        u8::from(state.sframe_enabled),
        state.sframe_epoch
    );
    let _ = rt
        .storage()
        .writer()
        .set_local_meta(meta_key, meta_val)
        .await;

    build_conversation_status(&rt, &conv_id).await
}

/// Returns complete E2EE & `SFrame` status, peer Safety Numbers, Key Changes, and Desync IDs.
pub async fn e2ee_get_conversation_status(
    conv_id: String,
) -> Result<ConversationE2eeStatusDto, CoreError> {
    if conv_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let local_uid = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    rt.phase4().ensure_e2ee_initialized(&local_uid)?;
    hydrate_conv_e2ee_meta(&rt, &conv_id).await;
    build_conversation_status(&rt, &conv_id).await
}

/// Computes or loads the deterministic 60-digit Safety Number for `peer_user_id` (`US-033` AC#1).
pub async fn e2ee_get_safety_number(
    conv_id: String,
    peer_user_id: String,
) -> Result<SafetyNumberDto, CoreError> {
    if peer_user_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _ = conv_id;
    let rt = get_runtime()?;
    let local_uid = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    rt.phase4().ensure_e2ee_initialized(&local_uid)?;
    resolve_peer_safety_number(&rt, peer_user_id.trim()).await
}

/// Marks a peer's 60-digit Safety Number / QR fingerprint as verified (`US-033` AC#1).
pub async fn e2ee_mark_identity_verified(
    conv_id: String,
    peer_user_id: String,
    fingerprint_hex: Option<String>,
) -> Result<SafetyNumberDto, CoreError> {
    if peer_user_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let local_uid = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    rt.phase4().ensure_e2ee_initialized(&local_uid)?;

    let peer_id = peer_user_id.trim();
    let (current, device_id) = resolve_peer_safety_number_with_device(&rt, peer_id).await?;
    let expected_fp = fingerprint_hex
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&current.fingerprint_hex);
    let now_ms = Utc::now().timestamp_millis();

    rt.phase4().with_trust_store(|trust| {
        trust.mark_verified(peer_id, &device_id, expected_fp, now_ms)?;
        Ok(())
    })?;
    if !conv_id.trim().is_empty() {
        let _ = rt.phase4().update_conv_e2ee(conv_id.trim(), |entry| {
            entry.key_changes.retain(|k| k.peer_user_id != peer_id);
        });
    }
    resolve_peer_safety_number(&rt, peer_id).await
}

/// Acknowledges a peer identity key change so messaging may resume cleanly (`US-033` AC#3).
pub async fn e2ee_acknowledge_key_change(
    conv_id: String,
    peer_user_id: String,
    peer_device_id: Option<String>,
) -> Result<(), CoreError> {
    if peer_user_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let local_uid = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    rt.phase4().ensure_e2ee_initialized(&local_uid)?;

    let peer_id = peer_user_id.trim();
    let (_, observed_device_id) = resolve_peer_safety_number_with_device(&rt, peer_id).await?;
    let device_id = peer_device_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&observed_device_id);

    rt.phase4().with_trust_store(|trust| {
        trust.acknowledge_key_change(peer_id, device_id)?;
        Ok(())
    })?;
    if !conv_id.trim().is_empty() {
        let _ = rt.phase4().update_conv_e2ee(conv_id.trim(), |entry| {
            entry.key_changes.retain(|k| k.peer_user_id != peer_id);
        });
    }
    Ok(())
}

/// Recovers a `DecryptionDesync` session or message by re-establishing key state (`US-033` AC#4).
pub fn e2ee_recover_desync_session(
    conv_id: String,
    message_or_peer_id: String,
) -> Result<bool, CoreError> {
    if conv_id.trim().is_empty() || message_or_peer_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let target = message_or_peer_id.trim();
    let _ = rt.phase4().update_conv_e2ee(conv_id.trim(), |entry| {
        entry.desync_message_ids.remove(target);
        entry.sframe_epoch = entry.sframe_epoch.saturating_add(1).max(1);
    });
    Ok(true)
}

/// Derives `SFrame` symmetric key material for SFU E2EE media encryption (`US-033`, `SEC-G4-H01`).
///
/// Backed by a CSPRNG `SenderKeyState` (`ring::rand::SystemRandom` 256-bit chain key) inside
/// [`crate::e2ee::GroupSenderKeyStore`] — never derived from public room/conversation/user IDs.
pub fn e2ee_derive_sframe_key(
    room_id: String,
    conv_id: String,
    epoch: u32,
) -> Result<SframeKeyMaterialDto, CoreError> {
    if room_id.trim().is_empty() || conv_id.trim().is_empty() || epoch == 0 {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let local_uid = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    let local_device = rt
        .http()
        .current_device_id()
        .unwrap_or_else(|| "local-device".to_owned());
    rt.phase4().ensure_e2ee_initialized(&local_uid)?;

    let clean_room = room_id.trim();
    let clean_conv = conv_id.trim();
    let material = rt.phase4().with_sender_keys(|store| {
        let (key_gen, _dist) =
            store.ensure_own_sender_key_for_epoch(clean_conv, &local_uid, &local_device, epoch)?;
        let derived = store.derive_own_sframe_key(clean_conv, clean_room, key_gen)?;
        Ok(derived)
    })?;
    Ok(SframeKeyMaterialDto {
        room_id,
        epoch: material.epoch,
        key_id: material.key_id,
        key_b64: material.key_b64(),
    })
}

/// Ingests iOS NSE append-only `*.spool.enc` AEAD files via `core-sdk` Single-Writer and deletes
/// processed spool files (`US-033` AC#2 — `0` `SQLite` WAL access from NSE, `SEC-G4-M01`).
pub async fn ingest_ios_nse_spool(
    spool_dir_path: Option<String>,
) -> Result<NseSpoolIngestReportDto, CoreError> {
    let rt = get_runtime()?;
    let spool_dir =
        resolve_sandboxed_spool_dir(&rt.config().db_dir_path, spool_dir_path.as_deref())?;
    let spool_key = resolve_ios_nse_spool_key(&rt)?;
    if !spool_dir.exists() {
        return Ok(NseSpoolIngestReportDto {
            files_scanned: 0,
            messages_ingested: 0,
            duplicates_skipped: 0,
            files_deleted: 0,
        });
    }

    let report =
        ingest_ios_nse_spool_into_writer(&spool_dir, &spool_key, rt.storage().writer()).await?;
    Ok(NseSpoolIngestReportDto {
        files_scanned: report.files_scanned,
        messages_ingested: report.messages_ingested,
        duplicates_skipped: report.duplicates_skipped,
        files_deleted: report.files_deleted,
    })
}

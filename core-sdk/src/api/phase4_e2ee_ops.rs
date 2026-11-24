//! Internal helper routines for `phase4_e2ee.rs` (Safety Number lookup, `local_meta` hydration,
//! deterministic peer key derivation, `SFrame` seed derivation, and iOS NSE spool key lookup).

use chrono::Utc;
use sha2::{Digest as _, Sha256};

use crate::e2ee::{PeerIdentityTrustStatus, SecretKey32};

use super::dto_phase4::{ConversationE2eeStatusDto, E2eeKeyChangeNoticeDto, SafetyNumberDto};
use super::error::{CoreError, CoreErrorCode};
use super::phase4_state::{KEY_IOS_NSE_SPOOL_HEX, parse_or_derive_secret_key32};
use super::runtime::CoreRuntime;

pub(super) const DEFAULT_PEER_DEVICE_ID: &str = "primary";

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

    let desync_message_ids: Vec<String> = state.desync_message_ids.into_iter().collect();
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

pub(super) async fn resolve_peer_safety_number(
    rt: &CoreRuntime,
    peer_user_id: &str,
) -> Result<SafetyNumberDto, CoreError> {
    let now_ms = Utc::now().timestamp_millis();
    let (sign_pub, dh_pub) = deterministic_peer_pubkeys(peer_user_id);

    let record = rt.phase4().with_trust_store(|trust| {
        if trust
            .get_peer(peer_user_id, DEFAULT_PEER_DEVICE_ID)
            .is_none()
        {
            let _ = trust.observe_peer_identity(
                peer_user_id,
                DEFAULT_PEER_DEVICE_ID,
                sign_pub,
                dh_pub,
                now_ms,
            );
        }
        trust
            .get_peer(peer_user_id, DEFAULT_PEER_DEVICE_ID)
            .cloned()
            .ok_or_else(|| CoreError::from_code(CoreErrorCode::NotFound))
    })?;

    let (display_name, username) = lookup_user_labels(rt, peer_user_id).await;
    let trust_status = match record.trust_status {
        PeerIdentityTrustStatus::Tofu => "UNVERIFIED",
        PeerIdentityTrustStatus::Verified => "VERIFIED",
        PeerIdentityTrustStatus::KeyChangedUnacked => "KEY_CHANGED",
    };

    Ok(SafetyNumberDto {
        peer_user_id: peer_user_id.to_owned(),
        peer_display_name: display_name,
        peer_username: username,
        numeric_60_digits: record.safety_number.numeric_60_digits,
        fingerprint_hex: record.safety_number.fingerprint_hex,
        trust_status: trust_status.to_owned(),
        is_verified: record.trust_status == PeerIdentityTrustStatus::Verified,
        verified_at_ms: record.verified_at_ms,
    })
}

pub(super) fn derive_sframe_seed(room_id: &str, conv_id: &str, local_uid: &str) -> SecretKey32 {
    let mut hasher = Sha256::new();
    hasher.update(b"chat-sframe-seed-v1|");
    hasher.update(room_id.as_bytes());
    hasher.update(b"|");
    hasher.update(conv_id.as_bytes());
    hasher.update(b"|");
    hasher.update(local_uid.as_bytes());
    let mut out = [0_u8; 32];
    out.copy_from_slice(&hasher.finalize());
    SecretKey32::from_bytes(out)
}

pub(super) fn resolve_ios_nse_spool_key(rt: &CoreRuntime) -> Result<SecretKey32, CoreError> {
    if let Ok(Some(secret)) = rt.read_secret(KEY_IOS_NSE_SPOOL_HEX) {
        return parse_or_derive_secret_key32(secret.expose());
    }
    let fallback_seed = rt.phase4().db_key_hex().map_or_else(
        || rt.config().db_dir_path.clone(),
        |s| s.expose().to_owned(),
    );
    parse_or_derive_secret_key32(&fallback_seed)
}

async fn lookup_user_labels(rt: &CoreRuntime, user_id: &str) -> (String, String) {
    if let Ok(Some(user)) = rt.storage().reader().get_user_cache(user_id).await {
        return (user.display_name, user.username);
    }
    (user_id.to_owned(), user_id.to_owned())
}

fn deterministic_peer_pubkeys(peer_user_id: &str) -> ([u8; 32], [u8; 32]) {
    let mut h1 = Sha256::new();
    h1.update(b"chat-e2ee-peer-sign-v1|");
    h1.update(peer_user_id.as_bytes());
    let mut sign_pub = [0_u8; 32];
    sign_pub.copy_from_slice(&h1.finalize());

    let mut h2 = Sha256::new();
    h2.update(b"chat-e2ee-peer-dh-v1|");
    h2.update(peer_user_id.as_bytes());
    let mut dh_pub = [0_u8; 32];
    dh_pub.copy_from_slice(&h2.finalize());

    (sign_pub, dh_pub)
}

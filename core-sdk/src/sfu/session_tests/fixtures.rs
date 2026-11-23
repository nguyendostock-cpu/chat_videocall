//! Shared `SfuSessionManager` factories and effect predicates for SFU session unit tests.

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::secrets::SecretString;
use crate::sfu::{
    DirectSfuJoinInput, MAX_CALL_JOIN_TOKEN_TTL_SECS, MakeBeforeBreakUpgradeInput,
    SfuSessionEffect, SfuSessionManager,
};
use crate::transport::CoreErrorCode;

pub(super) const JWT_SECRET_TOKEN: &str =
    "eyJhbGciOiJFZERTQSJ9.super-secret-sfu-join-token-payload.sig";

pub(super) fn p2p_manager() -> SfuSessionManager {
    let mut mgr = SfuSessionManager::new("u-alice", "dev-alice");
    mgr.attach_active_p2p_call("call-p2p-1", "u-bob")
        .expect("attach p2p");
    mgr
}

pub(super) fn sample_upgrade_input(count: usize) -> MakeBeforeBreakUpgradeInput {
    let participant_user_ids = (1..=count).map(|i| format!("u-{i}")).collect();
    MakeBeforeBreakUpgradeInput {
        call_id: "call-p2p-1".to_owned(),
        room_id: "sfu-room-1".to_owned(),
        signaling_endpoint: "wss://chat.example.com/sfu".to_owned(),
        call_join_token: SecretString::new(JWT_SECRET_TOKEN),
        expires_in_secs: MAX_CALL_JOIN_TOKEN_TTL_SECS,
        can_publish: true,
        can_screen_share: true,
        participant_user_ids,
    }
}

pub(super) fn sample_group_input(room_id: &str, count: usize, ttl: u64) -> DirectSfuJoinInput {
    DirectSfuJoinInput {
        room_id: room_id.to_owned(),
        signaling_endpoint: "wss://sfu.example".to_owned(),
        call_join_token: SecretString::new(JWT_SECRET_TOKEN),
        expires_in_secs: ttl,
        can_publish: true,
        can_screen_share: true,
        participant_user_ids: (1..=count).map(|i| format!("u-{i}")).collect(),
    }
}

pub(super) fn sfu_event(
    room_id: &str,
    event_type: &str,
    peer_user_id: &str,
    payload: &[u8],
) -> proto::SfuEvent {
    proto::SfuEvent {
        room_id: room_id.to_owned(),
        event_type: event_type.to_owned(),
        peer_user_id: peer_user_id.to_owned(),
        json_payload: payload.to_vec(),
    }
}

pub(super) fn has_close_p2p(effects: &[SfuSessionEffect]) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, SfuSessionEffect::CloseLegacyP2pPeerConnection { .. }))
}

pub(super) fn has_open_mbb(effects: &[SfuSessionEffect]) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            SfuSessionEffect::OpenSfuTransport {
                for_make_before_break: true,
                ..
            }
        )
    })
}

pub(super) fn has_rollback_with_code(
    effects: &[SfuSessionEffect],
    expected: CoreErrorCode,
) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            SfuSessionEffect::UpgradeRolledBackToP2p { code, .. } if *code == expected
        )
    })
}

pub(super) fn has_invite_third_party(effects: &[SfuSessionEffect]) -> bool {
    matches!(
        effects.first(),
        Some(SfuSessionEffect::SendWireSignal(p))
            if matches!(p.body, Some(wire_payload::Body::CallInviteThirdParty(_)))
    )
}

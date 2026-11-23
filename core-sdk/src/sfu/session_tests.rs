use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::secrets::SecretString;
use crate::transport::CoreErrorCode;

use crate::sfu::{
    DirectSfuJoinInput, MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS, MAX_CALL_JOIN_TOKEN_TTL_SECS,
    MAX_SFU_PARTICIPANTS, MakeBeforeBreakUpgradeInput, P2P_UPGRADE_INVITE_TIMEOUT_MS,
    RECONNECT_MEDIA_DEADLINE_MS, SfuControlActionKind, SfuEndReason, SfuMediaTrackKind,
    SfuSessionEffect, SfuSessionManager, SfuSessionPhase,
};

const JWT_SECRET_TOKEN: &str = "eyJhbGciOiJFZERTQSJ9.super-secret-sfu-join-token-payload.sig";

fn p2p_manager() -> SfuSessionManager {
    let mut mgr = SfuSessionManager::new("u-alice", "dev-alice");
    mgr.attach_active_p2p_call("call-p2p-1", "u-bob")
        .expect("attach p2p");
    mgr
}

fn sample_upgrade_input(count: usize) -> MakeBeforeBreakUpgradeInput {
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

fn sample_group_input(room_id: &str, count: usize, ttl: u64) -> DirectSfuJoinInput {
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

fn sfu_event(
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

fn has_close_p2p(effects: &[SfuSessionEffect]) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, SfuSessionEffect::CloseLegacyP2pPeerConnection { .. }))
}

fn has_open_mbb(effects: &[SfuSessionEffect]) -> bool {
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

fn has_rollback_with_code(effects: &[SfuSessionEffect], expected: CoreErrorCode) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            SfuSessionEffect::UpgradeRolledBackToP2p { code, .. } if *code == expected
        )
    })
}

fn has_invite_third_party(effects: &[SfuSessionEffect]) -> bool {
    matches!(
        effects.first(),
        Some(SfuSessionEffect::SendWireSignal(p))
            if matches!(p.body, Some(wire_payload::Body::CallInviteThirdParty(_)))
    )
}

#[test]
fn make_before_break_keeps_p2p_until_media_ready_within_1500ms() {
    // Arrange
    let mut mgr = p2p_manager();
    let inv_eff = mgr
        .invite_third_party("call-p2p-1", vec!["u-carol".to_owned()], 1_000)
        .expect("invite 3rd");
    assert_eq!(mgr.phase(), SfuSessionPhase::AwaitingThirdPartyAccept);
    assert!(has_invite_third_party(&inv_eff));

    // Act 1: begin parallel Make-Before-Break SFU setup -> P2P remains active!
    let up_eff = mgr
        .begin_make_before_break_upgrade(sample_upgrade_input(3), 2_000)
        .expect("begin upgrade");
    assert_eq!(mgr.phase(), SfuSessionPhase::UpgradingFromP2p);
    assert!(mgr.is_p2p_connection_active());
    assert!(has_open_mbb(&up_eff));
    assert!(!has_close_p2p(&up_eff));

    // Act 2: MEDIA_READY arrives at exact 1_500 ms boundary -> close legacy P2P!
    let ready_at = 2_000 + i64::try_from(MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS).unwrap();
    let ready_eff = mgr
        .on_sfu_event(&sfu_event("sfu-room-1", "MEDIA_READY", "", b""), ready_at)
        .expect("media ready");

    // Assert 2
    assert_eq!(mgr.phase(), SfuSessionPhase::Active);
    assert!(!mgr.is_p2p_connection_active());
    assert!(has_close_p2p(&ready_eff));
}

#[test]
fn make_before_break_redacts_join_token_from_debug_output() {
    // Arrange
    let mut mgr = p2p_manager();
    let up_input = sample_upgrade_input(3);
    let grp_input = sample_group_input("room-dbg", 3, 300);

    // Act
    let up_eff = mgr
        .begin_make_before_break_upgrade(up_input.clone(), 2_000)
        .expect("begin upgrade");

    // Assert
    for rendered in [
        format!("{up_input:?}"),
        format!("{grp_input:?}"),
        format!("{up_eff:?}"),
        format!("{mgr:?}"),
    ] {
        assert!(!rendered.contains(JWT_SECRET_TOKEN));
    }
}

#[test]
fn make_before_break_rolls_back_on_reject_and_45s_timeout() {
    // Arrange & Act 1: third-party reject preserves Active1to1 P2P
    let mut mgr = p2p_manager();
    let _ = mgr
        .invite_third_party("call-p2p-1", vec!["u-carol".to_owned()], 1_000)
        .expect("invite");
    let rej_eff = mgr
        .on_third_party_invite_rejected("call-p2p-1", "DECLINED")
        .expect("rejected");
    assert_eq!(mgr.phase(), SfuSessionPhase::Active1to1);
    assert!(mgr.is_p2p_connection_active());
    assert!(matches!(
        rej_eff.first(),
        Some(SfuSessionEffect::UpgradeRolledBackToP2p { .. })
    ));

    // Act 2: invite 45s timeout rolls back cleanly
    let _ = mgr
        .invite_third_party("call-p2p-1", vec!["u-carol".to_owned()], 10_000)
        .expect("invite 2");
    assert!(mgr.tick(54_999).is_empty());
    let timeout_at = 10_000 + i64::try_from(P2P_UPGRADE_INVITE_TIMEOUT_MS).unwrap();
    let to_eff = mgr.tick(timeout_at);

    // Assert 2
    assert_eq!(mgr.phase(), SfuSessionPhase::Active1to1);
    assert!(mgr.is_p2p_connection_active());
    assert!(!to_eff.is_empty());
}

#[test]
fn make_before_break_rolls_back_on_capacity_and_1500ms_handoff_timeout() {
    // Arrange & Act 1: ROOM_CAPACITY_REACHED error during upgrade rolls back cleanly
    let mut mgr = p2p_manager();
    let _ = mgr
        .begin_make_before_break_upgrade(sample_upgrade_input(3), 60_000)
        .expect("begin");
    let cap_eff = mgr
        .on_sfu_control_error(
            "sfu-room-1",
            CoreErrorCode::RoomCapacityReached,
            "room full",
        )
        .expect("cap err");
    assert_eq!(mgr.phase(), SfuSessionPhase::Active1to1);
    assert!(mgr.is_p2p_connection_active());
    assert!(has_rollback_with_code(
        &cap_eff,
        CoreErrorCode::RoomCapacityReached
    ));
    assert!(cap_eff.iter().any(|e| {
        matches!(e, SfuSessionEffect::CloseSfuTransport { room_id } if room_id == "sfu-room-1")
    }));

    // Act 2: handoff > 1_500 ms rolls back cleanly to Active1to1
    let _ = mgr
        .begin_make_before_break_upgrade(sample_upgrade_input(3), 70_000)
        .expect("begin 2");
    assert!(mgr.tick(71_500).is_empty());
    let handoff_to = mgr.tick(71_501);

    // Assert 2
    assert_eq!(mgr.phase(), SfuSessionPhase::Active1to1);
    assert!(mgr.is_p2p_connection_active());
    assert!(has_rollback_with_code(
        &handoff_to,
        CoreErrorCode::ServiceUnavailable
    ));
}

#[test]
fn group_call_enforces_token_ttl_and_max_16_participants() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let bad_ttl = sample_group_input("room-g", 3, 301);
    let too_many = sample_group_input("room-g", 17, 300);

    // Act & Assert 1: reject >300s TTL and 17th participant on join
    assert_eq!(
        mgr.join_group_call(bad_ttl, 1_000)
            .expect_err("ttl > 300s")
            .code(),
        CoreErrorCode::InvalidInput
    );
    assert_eq!(
        mgr.join_group_call(too_many, 1_000)
            .expect_err("17th peer")
            .code(),
        CoreErrorCode::RoomCapacityReached
    );

    // Act 2: 16 participants join and 17th PEER_JOINED is rejected
    let _ = mgr
        .join_group_call(
            sample_group_input("room-g", MAX_SFU_PARTICIPANTS, 300),
            1_000,
        )
        .expect("join 16");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 1_400)
        .expect("ready");
    let cap_evt = mgr
        .on_sfu_event(&sfu_event("room-g", "PEER_JOINED", "u-17", b""), 1_500)
        .expect_err("17th join event");

    // Assert 2
    assert_eq!(mgr.participants().len(), 16);
    assert_eq!(cap_evt.code(), CoreErrorCode::RoomCapacityReached);
}

#[test]
fn group_call_tracks_producers_and_top4_active_speakers() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let _ = mgr
        .join_group_call(sample_group_input("room-g", 5, 300), 1_000)
        .expect("join");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 1_200)
        .expect("ready");

    // Act
    let _ = mgr
        .on_sfu_event(
            &sfu_event(
                "room-g",
                "NEW_PRODUCER",
                "u-2",
                br#"{"producer_id":"prod-scr-2","kind":"screen_share"}"#,
            ),
            1_300,
        )
        .expect("producer");
    let _ = mgr
        .on_sfu_event(
            &sfu_event(
                "room-g",
                "ACTIVE_SPEAKERS",
                "",
                br#"{"speaker_ids":["u-2","u-3","u-4","u-5","u-6"]}"#,
            ),
            1_400,
        )
        .expect("speakers");

    // Assert
    assert_eq!(mgr.remote_producers().len(), 1);
    assert_eq!(
        mgr.remote_producers()[0].kind,
        SfuMediaTrackKind::ScreenShare
    );
    assert_eq!(mgr.active_speakers(), &["u-2", "u-3", "u-4", "u-5"]);
}

#[test]
fn group_call_reconnect_media_renegotiates_without_closing_room() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let _ = mgr
        .join_group_call(sample_group_input("room-g", 4, 300), 1_000)
        .expect("join");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 1_200)
        .expect("ready");

    // Act
    let _ = mgr
        .on_reconnect_media(
            &proto::ReconnectMedia {
                room_id: "room-g".to_owned(),
                jitter_ms: 400,
                reason: "SFU_WORKER_RESTART".to_owned(),
            },
            10_000,
        )
        .expect("reconnect media");
    assert!(mgr.is_room_open());
    assert!(mgr.tick(10_399).is_empty());
    let rec_eff = mgr.tick(10_400);
    let rec_done = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 12_000)
        .expect("reconnected");

    // Assert
    assert_eq!(mgr.phase(), SfuSessionPhase::Active);
    assert!(rec_eff.iter().any(|e| matches!(
        e,
        SfuSessionEffect::SendWireSignal(p)
            if matches!(p.body, Some(wire_payload::Body::SfuControlRequest(ref r)) if r.action == "JOIN")
    )));
    assert!(rec_done.iter().any(|e| matches!(
        e,
        SfuSessionEffect::MediaReconnected {
            elapsed_ms: 2_000,
            ..
        }
    )));
}

#[test]
fn group_call_enforces_token_expiry_peer_kicked_and_reconnect_timeout() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let _ = mgr
        .join_group_call(sample_group_input("room-g", 3, 300), 1_000)
        .expect("join");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 1_100)
        .expect("ready");

    // Act 1: token expiry at 301_000 ms and PEER_KICKED
    assert!(!mgr.is_token_expired(300_999));
    assert!(mgr.is_token_expired(301_000));
    assert_eq!(
        mgr.build_control_request(SfuControlActionKind::Join, b"{}".to_vec(), 301_000)
            .expect_err("expired token")
            .code(),
        CoreErrorCode::Unauthenticated
    );
    let kick_eff = mgr
        .on_sfu_event(&sfu_event("room-g", "PEER_KICKED", "u-1", b""), 302_000)
        .expect("kicked");

    // Assert 1
    assert_eq!(mgr.phase(), SfuSessionPhase::Ended);
    assert!(mgr.is_kicked());
    assert!(kick_eff.iter().any(|e| matches!(
        e,
        SfuSessionEffect::SessionEnded {
            reason: SfuEndReason::PeerKicked,
            code: Some(CoreErrorCode::Forbidden),
            ..
        }
    )));
    assert_eq!(
        mgr.on_reconnect_media(
            &proto::ReconnectMedia {
                room_id: "room-g".to_owned(),
                jitter_ms: 0,
                reason: "RETRY".to_owned(),
            },
            303_000,
        )
        .expect_err("kicked cannot reconnect")
        .code(),
        CoreErrorCode::Forbidden
    );
}

#[test]
fn group_call_ends_when_reconnect_media_exceeds_5000ms_deadline() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let _ = mgr
        .join_group_call(sample_group_input("room-2", 3, 120), 1_000)
        .expect("join 2");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-2", "MEDIA_READY", "", b""), 1_100)
        .expect("ready 2");

    // Act
    let _ = mgr
        .on_reconnect_media(
            &proto::ReconnectMedia {
                room_id: "room-2".to_owned(),
                jitter_ms: 100,
                reason: "SERVER_DRAINING".to_owned(),
            },
            2_000,
        )
        .expect("reconnect 2");
    let _ = mgr.tick(2_100);
    let deadline = 2_000 + i64::try_from(RECONNECT_MEDIA_DEADLINE_MS).unwrap();
    assert!(mgr.tick(deadline).is_empty());
    let timeout_eff = mgr.tick(deadline + 1);

    // Assert
    assert_eq!(mgr.phase(), SfuSessionPhase::Ended);
    assert!(timeout_eff.iter().any(|e| matches!(
        e,
        SfuSessionEffect::SessionEnded {
            reason: SfuEndReason::ReconnectTimeout,
            ..
        }
    )));
}

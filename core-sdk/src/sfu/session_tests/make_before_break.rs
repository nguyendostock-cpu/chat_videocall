//! Make-Before-Break P2P-to-SFU upgrade, redaction, and rollback tests.

use crate::sfu::{
    MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS, P2P_UPGRADE_INVITE_TIMEOUT_MS, SfuSessionEffect,
    SfuSessionPhase,
};
use crate::transport::CoreErrorCode;

use super::fixtures::{
    JWT_SECRET_TOKEN, has_close_p2p, has_invite_third_party, has_open_mbb, has_rollback_with_code,
    p2p_manager, sample_group_input, sample_upgrade_input, sfu_event,
};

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

    // Assert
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
    // Arrange
    let mut mgr = p2p_manager();

    // Act 1: third-party reject preserves Active1to1 P2P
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

    // Assert
    assert_eq!(mgr.phase(), SfuSessionPhase::Active1to1);
    assert!(mgr.is_p2p_connection_active());
    assert!(!to_eff.is_empty());
}

#[test]
fn make_before_break_rolls_back_on_capacity_and_1500ms_handoff_timeout() {
    // Arrange
    let mut mgr = p2p_manager();

    // Act 1: ROOM_CAPACITY_REACHED error during upgrade rolls back cleanly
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

    // Assert
    assert_eq!(mgr.phase(), SfuSessionPhase::Active1to1);
    assert!(mgr.is_p2p_connection_active());
    assert!(has_rollback_with_code(
        &handoff_to,
        CoreErrorCode::ServiceUnavailable
    ));
}

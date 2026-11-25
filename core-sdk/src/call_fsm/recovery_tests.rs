//! Unit tests for Wave 5 Track C `CallFsm` recovery (`ResumeActiveCall`, `PeerReconnecting`,
//! and 2-way `ReceiveIceRestart` resetting `ice_recovery` per `BLK-W5-02`).

use super::{CallCommand, CallEffect, CallFsm, CallMediaKind, CallState};

fn seed_active_audio_call(call_id: &str) -> CallFsm {
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(CallCommand::StartOutgoing {
            call_id: call_id.to_owned(),
            conversation_id: "conv-2".to_owned(),
            local_user_id: "u-a".to_owned(),
            local_device_id: "dev-a".to_owned(),
            remote_user_id: "u-b".to_owned(),
            media_kind: CallMediaKind::Audio,
            sdp_offer: "v=0-offer".to_owned(),
            now_ms: 1_000,
        })
        .unwrap();
    let _ = fsm
        .handle(CallCommand::ReceiveAnswer {
            call_id: call_id.to_owned(),
            callee_device_id: "dev-b".to_owned(),
            sdp_answer: "v=0-ans".to_owned(),
            now_ms: 2_000,
        })
        .unwrap();
    let _ = fsm
        .handle(CallCommand::MediaConnected {
            call_id: call_id.to_owned(),
            now_ms: 2_500,
        })
        .unwrap();
    fsm
}

#[test]
fn resume_active_call_and_ice_restart_answer_transition_to_active_and_clear_watchdog() {
    // Arrange
    let mut fsm = CallFsm::new();

    // Act 1: Cold-start ResumeActiveCall enters Reconnecting with original answered_at_ms
    let resume_effects = fsm
        .handle(CallCommand::ResumeActiveCall {
            call_id: "call-rec-1".to_owned(),
            conversation_id: "conv-1".to_owned(),
            local_user_id: "u-a".to_owned(),
            local_device_id: "dev-a".to_owned(),
            remote_user_id: "u-b".to_owned(),
            media_kind: CallMediaKind::Video,
            is_caller: true,
            started_at_ms: 10_000,
            answered_at_ms: 12_000,
            now_ms: 20_000,
        })
        .expect("ResumeActiveCall must succeed from Idle");
    assert_eq!(fsm.state(), CallState::Reconnecting);
    assert_eq!(fsm.session().unwrap().connected_at_ms, Some(12_000));
    assert!(matches!(
        resume_effects.as_slice(),
        [CallEffect::StateChanged {
            from: CallState::Idle,
            to: CallState::Reconnecting,
            ..
        }]
    ));

    // Act 2: ReceiveIceRestart(is_answer=true) moves Reconnecting -> Active & clears ice_recovery
    let restart_effects = fsm
        .handle(CallCommand::ReceiveIceRestart {
            call_id: "call-rec-1".to_owned(),
            sdp: "v=0-ice-answer".to_owned(),
            is_answer: true,
            now_ms: 21_500,
        })
        .expect("ReceiveIceRestart answer must succeed");

    // Assert
    assert_eq!(fsm.state(), CallState::Active);
    assert_eq!(restart_effects.len(), 2);
    assert!(matches!(
        restart_effects[0],
        CallEffect::ApplyRemoteSdp {
            is_offer: false,
            ..
        }
    ));
    assert!(matches!(
        restart_effects[1],
        CallEffect::StateChanged {
            from: CallState::Reconnecting,
            to: CallState::Active,
            ..
        }
    ));
    let tick_effects = fsm
        .handle(CallCommand::Tick { now_ms: 55_000 })
        .expect("tick");
    assert!(tick_effects.is_empty());
}

#[test]
fn peer_reconnecting_moves_active_call_to_reconnecting_until_media_connected() {
    // Arrange
    let mut fsm = seed_active_audio_call("call-peer-rec");
    assert_eq!(fsm.state(), CallState::Active);

    // Act 1: PeerReconnecting -> Reconnecting
    let recon = fsm
        .handle(CallCommand::PeerReconnecting {
            call_id: "call-peer-rec".to_owned(),
            now_ms: 5_000,
        })
        .unwrap();
    assert_eq!(fsm.state(), CallState::Reconnecting);
    assert!(matches!(
        recon.as_slice(),
        [CallEffect::StateChanged {
            from: CallState::Active,
            to: CallState::Reconnecting,
            ..
        }]
    ));

    // Act 2: ReceiveIceRestart(is_answer=false) stays Reconnecting until MediaConnected
    let offer_effs = fsm
        .handle(CallCommand::ReceiveIceRestart {
            call_id: "call-peer-rec".to_owned(),
            sdp: "v=0-restart-offer".to_owned(),
            is_answer: false,
            now_ms: 7_000,
        })
        .unwrap();
    assert_eq!(
        (fsm.state(), offer_effs.len()),
        (CallState::Reconnecting, 1)
    );

    let _ = fsm
        .handle(CallCommand::MediaConnected {
            call_id: "call-peer-rec".to_owned(),
            now_ms: 7_500,
        })
        .unwrap();

    // Assert
    assert_eq!(fsm.state(), CallState::Active);
    assert!(
        fsm.handle(CallCommand::Tick { now_ms: 40_000 })
            .unwrap()
            .is_empty()
    );
}

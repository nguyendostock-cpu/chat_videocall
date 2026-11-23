//! Unit tests for `call_fsm` Phase 3 SFU upgrade (`Active -> UpgradingToSfu -> ActiveSfu`),
//! Make-Before-Break `<= 1_500 ms`, clean rollback `UpgradingToSfu -> Active`, and `ActiveSfu`
//! (`ReconnectMedia`, `PeerKicked`, `Hangup`, Zero-PII `Debug`).

use chat_proto::v1::wire_payload;

use crate::sfu::{MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS, RECONNECT_MEDIA_DEADLINE_MS};

use super::{
    CallCommand, CallEffect, CallEndReason, CallFsm, CallFsmError, CallMediaKind, CallState,
};

const USER_LOCAL: &str = "00000000-0000-7000-8000-000000000001";
const USER_REMOTE: &str = "00000000-0000-7000-8000-000000000002";
const USER_THIRD: &str = "00000000-0000-7000-8000-000000000003";
const SECRET_SFU_JWT: &str = "eyJhbGciOiJFZERTQSJ9.secret-call-join-token.sig";

fn active_p2p_fsm(call_id: &str) -> CallFsm {
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(CallCommand::StartOutgoing {
            call_id: call_id.to_owned(),
            conversation_id: "conv-sfu".to_owned(),
            local_user_id: USER_LOCAL.to_owned(),
            local_device_id: "dev-1".to_owned(),
            remote_user_id: USER_REMOTE.to_owned(),
            media_kind: CallMediaKind::Video,
            sdp_offer: "v=0-offer".to_owned(),
            now_ms: 1_000,
        })
        .expect("start");
    let _ = fsm
        .handle(CallCommand::ReceiveAnswer {
            call_id: call_id.to_owned(),
            callee_device_id: "dev-2".to_owned(),
            sdp_answer: "v=0-answer".to_owned(),
            now_ms: 1_500,
        })
        .expect("answer");
    let _ = fsm
        .handle(CallCommand::MediaConnected {
            call_id: call_id.to_owned(),
            now_ms: 2_000,
        })
        .expect("connected");
    fsm
}

fn begin_upgrade_cmd(call_id: &str, now_ms: i64) -> CallCommand {
    CallCommand::BeginUpgradeToSfu {
        call_id: call_id.to_owned(),
        room_id: "sfu-room-1".to_owned(),
        sfu_signaling_endpoint: "wss://sfu.example".to_owned(),
        call_join_token: SECRET_SFU_JWT.to_owned(),
        participant_user_ids: vec![
            USER_LOCAL.to_owned(),
            USER_REMOTE.to_owned(),
            USER_THIRD.to_owned(),
        ],
        now_ms,
    }
}

#[test]
fn call_fsm_upgrades_active_to_upgrading_to_sfu_to_active_sfu_within_1500ms_and_redacts_token() {
    // Arrange
    let mut fsm = active_p2p_fsm("call-mbb");
    let cmd = begin_upgrade_cmd("call-mbb", 5_000);
    assert!(!format!("{cmd:?}").contains(SECRET_SFU_JWT));

    // Act 1: enter UpgradingToSfu (parallel SFU transport starts, P2P NOT closed yet)
    let up_eff = fsm.handle(cmd).expect("begin upgrade");
    assert_eq!(fsm.state(), CallState::UpgradingToSfu);
    assert!(fsm.has_active_call());
    assert_eq!(fsm.sfu_room_id(), Some("sfu-room-1"));
    assert!(!format!("{up_eff:?}").contains(SECRET_SFU_JWT));
    assert!(up_eff.iter().any(|e| matches!(
        e,
        CallEffect::StartSfuParallelTransport { room_id, .. } if room_id == "sfu-room-1"
    )));
    assert!(
        !up_eff
            .iter()
            .any(|e| matches!(e, CallEffect::CloseLegacyP2pConnection { .. }))
    );

    // Act 2: SfuMediaReady at exact 1_500 ms boundary -> ActiveSfu & closes old P2P
    let ready_at = 5_000 + i64::try_from(MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS).unwrap();
    let ready_eff = fsm
        .handle(CallCommand::SfuMediaReady {
            call_id: "call-mbb".to_owned(),
            room_id: "sfu-room-1".to_owned(),
            now_ms: ready_at,
        })
        .expect("media ready");

    // Assert
    assert_eq!(fsm.state(), CallState::ActiveSfu);
    assert!(fsm.has_active_call());
    assert!(ready_eff.iter().any(|e| matches!(
        e,
        CallEffect::CloseLegacyP2pConnection { call_id } if call_id == "call-mbb"
    )));
    assert!(ready_eff.iter().any(|e| matches!(
        e,
        CallEffect::StateChanged {
            from: CallState::UpgradingToSfu,
            to: CallState::ActiveSfu,
            ..
        }
    )));
}

#[test]
fn call_fsm_rolls_back_upgrading_to_sfu_to_active_on_failure_and_timeout() {
    // Arrange & Act 1: explicit FailSfuUpgrade restores Active 1-1 P2P cleanly
    let mut fsm = active_p2p_fsm("call-rb");
    let _ = fsm
        .handle(begin_upgrade_cmd("call-rb", 10_000))
        .expect("begin");
    let fail_eff = fsm
        .handle(CallCommand::FailSfuUpgrade {
            call_id: "call-rb".to_owned(),
            room_id: "sfu-room-1".to_owned(),
            reason: "ROOM_CAPACITY_REACHED".to_owned(),
            now_ms: 10_300,
        })
        .expect("rollback");

    assert_eq!(fsm.state(), CallState::Active);
    assert!(fsm.sfu_room_id().is_none());
    assert!(fail_eff.iter().any(|e| matches!(
        e,
        CallEffect::AbortSfuUpgrade {
            room_id,
            reason,
            ..
        } if room_id == "sfu-room-1" && reason == "ROOM_CAPACITY_REACHED"
    )));

    // Act 2: tick past 1_500 ms rolls back UpgradingToSfu -> Active
    let _ = fsm
        .handle(begin_upgrade_cmd("call-rb", 20_000))
        .expect("begin 2");
    assert!(
        fsm.handle(CallCommand::Tick { now_ms: 21_500 })
            .expect("t1")
            .is_empty()
    );
    let to_eff = fsm
        .handle(CallCommand::Tick { now_ms: 21_501 })
        .expect("t2");
    assert_eq!(fsm.state(), CallState::Active);
    assert!(to_eff.iter().any(|e| matches!(
        e,
        CallEffect::StateChanged {
            from: CallState::UpgradingToSfu,
            to: CallState::Active,
            ..
        }
    )));

    // Act 3: SfuMediaReady arriving > 1_500 ms after start also rolls back cleanly
    let _ = fsm
        .handle(begin_upgrade_cmd("call-rb", 30_000))
        .expect("begin 3");
    let late_eff = fsm
        .handle(CallCommand::SfuMediaReady {
            call_id: "call-rb".to_owned(),
            room_id: "sfu-room-1".to_owned(),
            now_ms: 31_501,
        })
        .expect("late ready");
    assert_eq!(fsm.state(), CallState::Active);
    assert!(
        late_eff
            .iter()
            .any(|e| matches!(e, CallEffect::AbortSfuUpgrade { .. }))
    );
}

fn ready_sfu_fsm(call_id: &str) -> CallFsm {
    let mut fsm = active_p2p_fsm(call_id);
    let _ = fsm
        .handle(begin_upgrade_cmd(call_id, 1_000))
        .expect("begin");
    let _ = fsm
        .handle(CallCommand::SfuMediaReady {
            call_id: call_id.to_owned(),
            room_id: "sfu-room-1".to_owned(),
            now_ms: 1_400,
        })
        .expect("ready");
    fsm
}

#[test]
fn call_fsm_active_sfu_handles_reconnect_media_within_5000ms() {
    // Arrange
    let mut fsm = ready_sfu_fsm("call-sfu-ops");

    // Act: ReconnectMedia keeps ActiveSfu open and completes on SfuMediaReady <= 5_000 ms
    let rec_eff = fsm
        .handle(CallCommand::ReconnectMedia {
            call_id: "call-sfu-ops".to_owned(),
            room_id: "sfu-room-1".to_owned(),
            jitter_ms: 250,
            reason: "SFU_WORKER_RESTART".to_owned(),
            now_ms: 10_000,
        })
        .expect("reconnect");
    assert_eq!(fsm.state(), CallState::ActiveSfu);
    assert!(fsm.is_sfu_reconnecting());
    assert!(matches!(rec_eff[0], CallEffect::ReconnectSfuMedia { .. }));

    let done_eff = fsm
        .handle(CallCommand::SfuMediaReady {
            call_id: "call-sfu-ops".to_owned(),
            room_id: "sfu-room-1".to_owned(),
            now_ms: 14_500,
        })
        .expect("reconnected");

    // Assert
    assert_eq!(fsm.state(), CallState::ActiveSfu);
    assert!(!fsm.is_sfu_reconnecting());
    assert!(matches!(
        done_eff[0],
        CallEffect::SfuMediaReconnected { .. }
    ));
}

#[test]
fn call_fsm_active_sfu_handles_peer_kicked_local_and_remote() {
    // Arrange
    let mut fsm = ready_sfu_fsm("call-sfu-kick");

    // Act 1: remote peer kicked keeps ActiveSfu alive
    let remote_kick = fsm
        .handle(CallCommand::PeerKicked {
            call_id: "call-sfu-kick".to_owned(),
            room_id: "sfu-room-1".to_owned(),
            peer_user_id: USER_THIRD.to_owned(),
            now_ms: 15_000,
        })
        .expect("remote kick");
    assert_eq!(fsm.state(), CallState::ActiveSfu);
    assert!(matches!(remote_kick[0], CallEffect::SfuPeerKicked { .. }));

    // Act 2: local peer kicked ends call with PeerKicked and closes SFU transport
    let local_kick = fsm
        .handle(CallCommand::PeerKicked {
            call_id: "call-sfu-kick".to_owned(),
            room_id: "sfu-room-1".to_owned(),
            peer_user_id: USER_LOCAL.to_owned(),
            now_ms: 16_000,
        })
        .expect("local kick");

    // Assert
    assert_eq!(fsm.state(), CallState::Ended);
    assert_eq!(
        fsm.session().expect("s").end_reason,
        Some(CallEndReason::PeerKicked)
    );
    assert!(local_kick.iter().any(|e| matches!(
        e,
        CallEffect::CloseSfuTransport { room_id, .. } if room_id == "sfu-room-1"
    )));
}

#[test]
fn call_fsm_active_sfu_handles_hangup_and_reconnect_timeout() {
    // Arrange & Act 1: Hangup from ActiveSfu closes SFU transport
    let mut fsm = ready_sfu_fsm("call-sfu-hangup");
    let hang_eff = fsm
        .handle(CallCommand::Hangup {
            call_id: "call-sfu-hangup".to_owned(),
            reason: CallEndReason::Normal,
            now_ms: 2_000,
        })
        .expect("hangup");
    assert_eq!(fsm.state(), CallState::Ended);
    assert!(hang_eff.iter().any(|e| matches!(
        e,
        CallEffect::SendSignal(p) if matches!(p.body, Some(wire_payload::Body::CallHangup(_)))
    )));
    assert!(hang_eff.iter().any(|e| matches!(
        e,
        CallEffect::CloseSfuTransport { room_id, .. } if room_id == "sfu-room-1"
    )));

    // Arrange & Act 2: ReconnectMedia > 5_000 ms timeout ends cleanly
    let mut fsm2 = ready_sfu_fsm("call-sfu-rec-to");
    let _ = fsm2
        .handle(CallCommand::ReconnectMedia {
            call_id: "call-sfu-rec-to".to_owned(),
            room_id: "sfu-room-1".to_owned(),
            jitter_ms: 100,
            reason: "SERVER_DRAINING".to_owned(),
            now_ms: 10_000,
        })
        .expect("rec 2");
    let deadline = 10_000 + i64::try_from(RECONNECT_MEDIA_DEADLINE_MS).unwrap();
    assert!(
        fsm2.handle(CallCommand::Tick { now_ms: deadline })
            .expect("at 5s")
            .is_empty()
    );
    let rec_timeout = fsm2
        .handle(CallCommand::Tick {
            now_ms: deadline + 1,
        })
        .expect("after 5s");

    // Assert
    assert_eq!(fsm2.state(), CallState::Ended);
    assert!(
        rec_timeout
            .iter()
            .any(|e| matches!(e, CallEffect::CloseSfuTransport { .. }))
    );
    assert_eq!(
        fsm2.handle(begin_upgrade_cmd("call-sfu-rec-to", 20_000)),
        Err(CallFsmError::InvalidTransition {
            from: CallState::Ended,
            action: "begin_upgrade_to_sfu",
        })
    );
}

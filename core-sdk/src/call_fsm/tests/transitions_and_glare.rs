//! State transition, Glare tie-breaker, answered-elsewhere, and placeholder replacement tests.

use super::super::{
    CallCommand, CallEffect, CallEndReason, CallFsm, CallMediaKind, CallState, local_wins_glare,
};
use super::fixtures::{
    SECRET_SDP, USER_HIGH, USER_LOW, establish_active_call, incoming_cmd, start_outgoing_cmd,
};

#[test]
fn fsm_transitions_idle_to_active_reconnecting_and_ended() {
    // Arrange
    let mut fsm = establish_active_call("call-1");
    assert_eq!(fsm.state(), CallState::Active);
    assert_eq!(fsm.session().expect("meta").connected_at_ms, Some(2_000));

    // Act
    fsm.handle(CallCommand::MediaDisconnected {
        call_id: "call-1".to_owned(),
        now_ms: 5_000,
    })
    .expect("disconnected");
    assert_eq!(fsm.state(), CallState::Reconnecting);

    fsm.handle(CallCommand::MediaConnected {
        call_id: "call-1".to_owned(),
        now_ms: 8_000,
    })
    .expect("reconnected");
    assert_eq!(fsm.state(), CallState::Active);

    let end_eff = fsm
        .handle(CallCommand::Hangup {
            call_id: "call-1".to_owned(),
            reason: CallEndReason::Normal,
            now_ms: 12_000,
        })
        .expect("hangup");

    // Assert
    assert_eq!(fsm.state(), CallState::Ended);
    assert!(!fsm.has_active_call());
    assert!(end_eff.iter().any(|e| matches!(
        e,
        CallEffect::CleanupCallKit {
            reason: CallEndReason::Normal,
            ..
        }
    )));
}

#[test]
fn glare_tie_breaker_local_wins_when_local_uuid_is_lower() {
    // Arrange
    assert!(local_wins_glare(USER_LOW, USER_HIGH));
    assert!(!local_wins_glare(USER_HIGH, USER_LOW));
    assert!(local_wins_glare(&USER_LOW.to_uppercase(), USER_HIGH));
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(start_outgoing_cmd(
            "call-local",
            "conv-g",
            USER_LOW,
            USER_HIGH,
            CallMediaKind::Audio,
            1_000,
        ))
        .expect("start");

    // Act
    let effects = fsm
        .handle(incoming_cmd(
            "call-remote",
            "conv-g",
            USER_LOW,
            USER_HIGH,
            1_100,
            1_200,
        ))
        .expect("glare");

    // Assert
    assert_eq!(fsm.state(), CallState::OutgoingRinging);
    assert_eq!(fsm.session().expect("s").call_id, "call-local");
    assert!(matches!(
        effects[0],
        CallEffect::GlareResolved {
            local_wins: true,
            ..
        }
    ));
}

#[test]
fn glare_tie_breaker_local_yields_when_remote_uuid_is_lower() {
    // Arrange
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(start_outgoing_cmd(
            "call-local-2",
            "conv-g",
            USER_HIGH,
            USER_LOW,
            CallMediaKind::Audio,
            1_000,
        ))
        .expect("start");

    // Act
    let effects = fsm
        .handle(incoming_cmd(
            "call-remote-win",
            "conv-g",
            USER_HIGH,
            USER_LOW,
            1_100,
            1_200,
        ))
        .expect("glare");

    // Assert
    assert_eq!(fsm.state(), CallState::IncomingRinging);
    assert_eq!(fsm.session().expect("s").call_id, "call-remote-win");
    assert!(matches!(
        effects[0],
        CallEffect::GlareResolved {
            local_wins: false,
            ..
        }
    ));
}

#[test]
fn receive_answered_elsewhere_ignores_same_local_device_and_ends_for_other_device() {
    // Arrange
    let mut winning_fsm = CallFsm::new();
    let _ = winning_fsm
        .handle(incoming_cmd(
            "call-ae-1",
            "conv-1",
            USER_LOW,
            USER_HIGH,
            1_000,
            1_100,
        ))
        .expect("incoming");
    let _ = winning_fsm
        .handle(CallCommand::AcceptIncoming {
            call_id: "call-ae-1".to_owned(),
            sdp_answer: SECRET_SDP.to_owned(),
            now_ms: 1_200,
        })
        .expect("accept");

    let mut losing_fsm = CallFsm::new();
    let _ = losing_fsm
        .handle(incoming_cmd(
            "call-ae-1",
            "conv-1",
            USER_LOW,
            USER_HIGH,
            1_000,
            1_100,
        ))
        .expect("incoming losing");

    // Act
    let ignored_eff = winning_fsm
        .handle(CallCommand::ReceiveAnsweredElsewhere {
            call_id: "call-ae-1".to_owned(),
            winning_device_id: "dev-b".to_owned(),
            now_ms: 1_250,
        })
        .expect("same device ignored");
    let ended_eff = losing_fsm
        .handle(CallCommand::ReceiveAnsweredElsewhere {
            call_id: "call-ae-1".to_owned(),
            winning_device_id: "dev-other".to_owned(),
            now_ms: 1_250,
        })
        .expect("other device ended");

    // Assert
    assert!(ignored_eff.is_empty());
    assert_eq!(winning_fsm.state(), CallState::Connecting);
    assert_eq!(winning_fsm.session().expect("s").end_reason, None);

    assert_eq!(losing_fsm.state(), CallState::Ended);
    assert_eq!(
        losing_fsm.session().expect("s").end_reason,
        Some(CallEndReason::AnsweredElsewhere)
    );
    assert!(ended_eff.iter().any(|e| matches!(
        e,
        CallEffect::CleanupCallKit {
            reason: CallEndReason::AnsweredElsewhere,
            ..
        }
    )));
}

#[test]
fn update_remote_user_id_replaces_peer_placeholder_only() {
    // Arrange
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(incoming_cmd(
            "call-push-1",
            "conv-1",
            USER_LOW,
            "peer",
            1_000,
            1_100,
        ))
        .expect("incoming push");

    // Act
    fsm.update_remote_user_id_if_placeholder("call-push-1", USER_HIGH);
    fsm.update_remote_user_id_if_placeholder("call-push-1", "other-user-ignored");

    // Assert
    assert_eq!(fsm.session().expect("s").remote_user_id, USER_HIGH);
}

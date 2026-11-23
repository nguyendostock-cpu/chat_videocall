//! Unit tests for 45s timeout, cancel/reject/hangup event recording, and control-priority relay.

use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::push::CallCancelPushReason;
use crate::ws::FramePriority;

use super::super::types::CallEndOutcome;
use super::fixtures::{DeliveredTarget, invite_body, new_harness, ordered_user_pair, session_for};

#[tokio::test]
async fn timeout_45s_emits_call_timeout_push_cancel_and_missed_call_event() {
    // Arrange
    let h = new_harness(100_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());

    h.manager
        .handle_signal(&sess_a, invite_body("call-miss", conv))
        .await
        .unwrap();
    let _drained_ws = h.ws.take();

    // Act
    h.clock.set(Utc.timestamp_millis_opt(144_999).unwrap());
    let before_deadline = h.manager.sweep_expired_ringing().await;
    h.clock.set(Utc.timestamp_millis_opt(145_000).unwrap());
    let at_deadline = h.manager.sweep_expired_ringing().await;

    // Assert
    assert_eq!(before_deadline, 0);
    assert_eq!(at_deadline, 1);
    assert_eq!(h.manager.active_call_count(), 0);

    let frames = h.ws.take();
    let timeout_users: Vec<Uuid> = frames
        .iter()
        .filter_map(|f| match (&f.target, &f.payload.body) {
            (DeliveredTarget::User(uid), Some(wire_payload::Body::CallTimeout(t)))
                if t.call_id == "call-miss" =>
            {
                Some(*uid)
            }
            _ => None,
        })
        .collect();
    assert_eq!(timeout_users, vec![user_a, user_b]);
    let delivers = frames
        .iter()
        .filter(|f| {
            matches!(
                &f.payload.body,
                Some(wire_payload::Body::MessageDeliver(d))
                    if d.message.as_ref().is_some_and(|m| m.msg_type == proto::MessageType::CallEvent as i32 && m.seq_id == 1)
            )
        })
        .count();
    assert_eq!(delivers, 2);

    let cancels = h.push.take_cancels();
    assert_eq!(cancels.len(), 1);
    assert_eq!(cancels[0].reason, CallCancelPushReason::Timeout);

    let records = h.recorder.take();
    assert_eq!(records.len(), 1);
    assert_eq!(
        (records[0].outcome, records[0].duration_secs),
        (CallEndOutcome::Missed, 0)
    );
}

#[tokio::test]
async fn cancel_and_reject_record_call_events_with_zero_duration() {
    // Arrange
    let h = new_harness(50_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());
    let sess_b = session_for(user_b, Uuid::new_v4());

    // Act
    h.manager
        .handle_signal(&sess_a, invite_body("c-1", conv))
        .await
        .unwrap();
    h.manager
        .handle_signal(
            &sess_a,
            wire_payload::Body::CallCancel(proto::CallCancel {
                call_id: "c-1".to_owned(),
                reason: "CALLER_CANCELED".to_owned(),
            }),
        )
        .await
        .unwrap();

    h.manager
        .handle_signal(&sess_a, invite_body("c-2", conv))
        .await
        .unwrap();
    h.manager
        .handle_signal(
            &sess_b,
            wire_payload::Body::CallReject(proto::CallReject {
                call_id: "c-2".to_owned(),
                reason: "DECLINED".to_owned(),
            }),
        )
        .await
        .unwrap();

    // Assert
    let records = h.recorder.take();
    assert_eq!(records.len(), 2);
    assert_eq!(
        (records[0].outcome, records[0].duration_secs),
        (CallEndOutcome::Canceled, 0)
    );
    assert_eq!(
        (records[1].outcome, records[1].duration_secs),
        (CallEndOutcome::Rejected, 0)
    );
}

#[tokio::test]
async fn hangup_after_answer_records_completed_call_event_with_duration() {
    // Arrange
    let h = new_harness(50_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());
    let sess_b = session_for(user_b, Uuid::new_v4());

    // Act
    h.manager
        .handle_signal(&sess_a, invite_body("c-3", conv))
        .await
        .unwrap();
    h.clock.set(Utc.timestamp_millis_opt(52_000).unwrap());
    h.manager
        .handle_signal(
            &sess_b,
            wire_payload::Body::CallAnswer(proto::CallAnswer {
                call_id: "c-3".to_owned(),
                callee_device_id: String::new(),
                sdp_answer: "v=0\r\nans".to_owned(),
            }),
        )
        .await
        .unwrap();
    h.clock.set(Utc.timestamp_millis_opt(115_000).unwrap());
    h.manager
        .handle_signal(
            &sess_a,
            wire_payload::Body::CallHangup(proto::CallHangup {
                call_id: "c-3".to_owned(),
                reason: "NORMAL".to_owned(),
            }),
        )
        .await
        .unwrap();

    // Assert
    let records = h.recorder.take();
    assert_eq!(records.len(), 1);
    assert_eq!(
        (records[0].outcome, records[0].duration_secs),
        (CallEndOutcome::Completed, 63)
    );
}

#[tokio::test]
async fn control_priority_relay_routes_media_signals_and_blocks_intruder() {
    // Arrange
    let h = new_harness(10_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());
    let sess_b = session_for(user_b, Uuid::new_v4());

    h.manager
        .handle_signal(&sess_a, invite_body("call-relay", conv))
        .await
        .unwrap();
    let _drained_ws = h.ws.take();

    // Act
    let [ringing, ice, restart, media] = sample_relay_bodies("call-relay");
    h.manager.handle_signal(&sess_b, ringing).await.unwrap();
    h.manager.handle_signal(&sess_a, ice).await.unwrap();
    h.manager.handle_signal(&sess_a, restart).await.unwrap();
    h.manager.handle_signal(&sess_a, media).await.unwrap();

    let intruder = session_for(Uuid::from_u128(99), Uuid::new_v4());
    let err = h
        .manager
        .handle_signal(
            &intruder,
            wire_payload::Body::CallHangup(proto::CallHangup {
                call_id: "call-relay".to_owned(),
                reason: "HIJACK".to_owned(),
            }),
        )
        .await
        .unwrap_err();

    // Assert
    let frames = h.ws.take();
    assert_eq!(frames.len(), 4);
    assert!(frames.iter().all(|f| f.priority == FramePriority::Control));
    assert_eq!(err.error_code(), ErrorCode::Forbidden);
}

fn sample_relay_bodies(call_id: &str) -> [wire_payload::Body; 4] {
    [
        wire_payload::Body::CallRinging(proto::CallRinging {
            call_id: call_id.to_owned(),
            callee_device_id: String::new(),
        }),
        wire_payload::Body::CallIceCandidate(proto::CallIceCandidate {
            call_id: call_id.to_owned(),
            candidate: "candidate:1 1 UDP 2122252543 198.51.100.42 54321 typ host".to_owned(),
            sdp_mid: "0".to_owned(),
            sdp_mline_index: 0,
        }),
        wire_payload::Body::CallIceRestart(proto::CallIceRestart {
            call_id: call_id.to_owned(),
            sdp_offer: "v=0\r\nrestart".to_owned(),
            is_answer: false,
        }),
        wire_payload::Body::CallMediaStateUpdate(proto::CallMediaStateUpdate {
            call_id: call_id.to_owned(),
            mic_muted: true,
            camera_enabled: false,
            screen_share_active: false,
            audio_first_fallback_active: true,
        }),
    ]
}

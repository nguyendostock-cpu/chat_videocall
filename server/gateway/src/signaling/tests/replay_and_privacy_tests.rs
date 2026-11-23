//! Unit tests for offline-wake ringing invite replay and Zero-PII SDP/ICE redaction.

use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::FramePriority;

use super::super::types::{
    RedactedSignalSummary, ValidatedCallAnswer, ValidatedCallInvite, ValidatedIceCandidate,
    ValidatedIceRestart,
};
use super::fixtures::{DeliveredTarget, invite_body, new_harness, ordered_user_pair, session_for};

#[test]
fn zero_pii_debug_redacts_sdp_and_ice_candidate_ips() {
    // Arrange
    let conv = Uuid::new_v4();
    let ice_body = wire_payload::Body::CallIceCandidate(proto::CallIceCandidate {
        call_id: "c".to_owned(),
        candidate: "candidate:1 1 UDP 2122252543 198.51.100.42 54321 typ host".to_owned(),
        sdp_mid: "0".to_owned(),
        sdp_mline_index: 0,
    });
    let restart_body = wire_payload::Body::CallIceRestart(proto::CallIceRestart {
        call_id: "c".to_owned(),
        sdp_offer: "v=0\r\na=fingerprint:sha-256 SECRET_SDP_FINGERPRINT".to_owned(),
        is_answer: false,
    });
    let parsed_invite = ValidatedCallInvite::parse(
        proto::CallInvite {
            call_id: "c".to_owned(),
            conversation_id: conv.to_string(),
            caller_user_id: String::new(),
            caller_device_id: String::new(),
            media_kind: proto::CallMediaKind::Audio as i32,
            sdp_offer: "SECRET_OFFER_IP_203.0.113.7".to_owned(),
            created_at_ms: 1,
        },
        1,
    )
    .unwrap();
    let parsed_answer = ValidatedCallAnswer::parse(proto::CallAnswer {
        call_id: "c".to_owned(),
        callee_device_id: String::new(),
        sdp_answer: "SECRET_ANSWER_IP_203.0.113.8".to_owned(),
    })
    .unwrap();
    let parsed_ice = ValidatedIceCandidate::parse(proto::CallIceCandidate {
        call_id: "c".to_owned(),
        candidate: "SECRET_CANDIDATE_IP_203.0.113.9".to_owned(),
        sdp_mid: "0".to_owned(),
        sdp_mline_index: 0,
    })
    .unwrap();
    let parsed_restart = ValidatedIceRestart::parse(proto::CallIceRestart {
        call_id: "c".to_owned(),
        sdp_offer: "SECRET_RESTART_IP_203.0.113.10".to_owned(),
        is_answer: true,
    })
    .unwrap();

    // Act
    let combined = format!(
        "{:?} {:?} {parsed_invite:?} {parsed_answer:?} {parsed_ice:?} {parsed_restart:?}",
        RedactedSignalSummary(&ice_body),
        RedactedSignalSummary(&restart_body),
    );

    // Assert
    for secret in [
        "198.51.100.42",
        "SECRET_SDP_FINGERPRINT",
        "203.0.113.7",
        "203.0.113.8",
        "203.0.113.9",
        "203.0.113.10",
    ] {
        assert!(!combined.contains(secret), "leaked {secret}");
    }
}

#[tokio::test]
async fn replay_ringing_invite_delivers_sdp_to_callee_and_clears_on_answer() {
    // Arrange
    let h = new_harness(50_000);
    let (alice, bob) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, alice, bob);
    let dev_a = Uuid::new_v4();
    let dev_b_wake = Uuid::new_v4();
    let dev_b_late = Uuid::new_v4();
    let sess_a = session_for(alice, dev_a);
    let sess_b_wake = session_for(bob, dev_b_wake);
    let sess_b_late = session_for(bob, dev_b_late);

    h.manager
        .handle_signal(&sess_a, invite_body("call-replay-1", conv))
        .await
        .unwrap();
    let _drained_ws = h.ws.take();

    // Act & Assert 1: caller gets 0; callee wake reconnect gets full CallInvite + SDP
    assert_eq!(h.manager.replay_ringing_invite_for_session(&sess_a), 0);
    assert_eq!(h.manager.replay_ringing_invite_for_session(&sess_b_wake), 1);
    let replayed = h.ws.take();
    assert_eq!(replayed.len(), 1);
    assert_eq!(replayed[0].priority, FramePriority::Control);
    assert!(matches!(
        &replayed[0].target,
        DeliveredTarget::Device(u, d) if *u == bob && *d == dev_b_wake
    ));
    assert!(matches!(
        &replayed[0].payload.body,
        Some(wire_payload::Body::CallInvite(inv))
            if inv.call_id == "call-replay-1"
                && inv.caller_user_id == alice.to_string()
                && inv.caller_device_id == dev_a.to_string()
                && inv.sdp_offer == "v=0\r\no=- 1 2 IN IP4 198.51.100.10\r\n"
    ));

    // Act & Assert 2: after CallAnswer, pending_sdp_offer is cleared and replay returns 0
    h.manager
        .handle_signal(
            &sess_b_wake,
            wire_payload::Body::CallAnswer(proto::CallAnswer {
                call_id: "call-replay-1".to_owned(),
                callee_device_id: String::new(),
                sdp_answer: "v=0\r\nanswer".to_owned(),
            }),
        )
        .await
        .unwrap();
    let _drained_after_answer = h.ws.take();
    assert_eq!(h.manager.replay_ringing_invite_for_session(&sess_b_late), 0);
    assert!(h.ws.take().is_empty());
}

#[tokio::test]
async fn replay_ringing_invite_stops_after_timeout_and_redacts_session_sdp() {
    // Arrange
    let h = new_harness(50_000);
    let (alice, bob) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, alice, bob);
    let sess_a = session_for(alice, Uuid::new_v4());
    let sess_b = session_for(bob, Uuid::new_v4());

    h.manager
        .handle_signal(&sess_a, invite_body("call-replay-expired", conv))
        .await
        .unwrap();
    let _drained_ws = h.ws.take();

    // Act: advance past 45s ring timeout -> replay returns 0 even before sweeper runs
    h.clock.set(Utc.timestamp_millis_opt(95_000).unwrap());
    let replayed = h.manager.replay_ringing_invite_for_session(&sess_b);
    let mgr_debug = format!("{:?}", h.manager);

    // Assert
    assert_eq!(replayed, 0);
    assert!(h.ws.take().is_empty());
    assert!(!mgr_debug.contains("198.51.100.10"));
}

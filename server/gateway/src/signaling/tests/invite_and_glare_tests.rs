//! Unit tests for 1-1 call invites, blocks, GCRA rate limiting, glare tie-breaking, busy, and multi-device answer.

use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::push::CallCancelPushReason;
use crate::ws::FramePriority;

use super::super::domain::resolve_glare_winner;
use super::fixtures::{DeliveredTarget, invite_body, new_harness, ordered_user_pair, session_for};

#[tokio::test]
async fn invite_enforces_direct_room_blocks_and_gcra_5_per_minute() {
    // Arrange
    let h = new_harness(1_760_000_000_000);
    let (alice, bob) = ordered_user_pair();
    let alice_sess = session_for(alice, Uuid::new_v4());
    let direct_room = Uuid::new_v4();
    let group_room = Uuid::new_v4();
    h.rooms.register_direct(direct_room, alice, bob);
    h.rooms.register_group(group_room);

    // Act & Assert: group room rejected
    let err = h
        .manager
        .handle_signal(&alice_sess, invite_body("c-grp", group_room))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::InvalidInput);

    // Act & Assert: blocked peer rejected
    h.rooms.add_block(bob, alice);
    let err = h
        .manager
        .handle_signal(&alice_sess, invite_body("c-blk", direct_room))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::Forbidden);

    // Act & Assert: GCRA 5/min/user enforced on 6th call
    let h2 = new_harness(1_760_000_000_000);
    h2.rooms.register_direct(direct_room, alice, bob);
    for idx in 0..5 {
        let cid = format!("call-gcra-{idx}");
        h2.manager
            .handle_signal(&alice_sess, invite_body(&cid, direct_room))
            .await
            .unwrap();
        h2.manager
            .handle_signal(
                &alice_sess,
                wire_payload::Body::CallCancel(proto::CallCancel {
                    call_id: cid,
                    reason: "TEST".to_owned(),
                }),
            )
            .await
            .unwrap();
    }
    let sixth = h2
        .manager
        .handle_signal(&alice_sess, invite_body("call-gcra-5", direct_room))
        .await
        .unwrap_err();
    assert_eq!(sixth.error_code(), ErrorCode::RateLimited);
}

#[tokio::test]
async fn glare_existing_smaller_uuid_wins_and_cancels_losing_call() {
    // Arrange
    let h = new_harness(10_000);
    let (user_a, user_b) = ordered_user_pair();
    assert_eq!(resolve_glare_winner(user_a, user_b), user_a);
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());
    let sess_b = session_for(user_b, Uuid::new_v4());

    h.manager
        .handle_signal(&sess_a, invite_body("call-a", conv))
        .await
        .unwrap();
    let _drained_ws = h.ws.take();
    let _drained_push = h.push.take_incoming();

    // Act: B calls A 250ms later (< 500ms) -> A's existing call wins
    h.clock.set(Utc.timestamp_millis_opt(10_250).unwrap());
    h.manager
        .handle_signal(&sess_b, invite_body("call-b", conv))
        .await
        .unwrap();

    // Assert
    assert_eq!(h.manager.active_call_count(), 1);
    let frames = h.ws.take();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].priority, FramePriority::Control);
    assert!(matches!(
        &frames[0].payload.body,
        Some(wire_payload::Body::CallCancel(c)) if c.call_id == "call-b" && c.reason == "GLARE_LOST"
    ));
    assert!(h.recorder.take().is_empty());
}

#[tokio::test]
async fn glare_incoming_smaller_uuid_replaces_existing_call_cleanly() {
    // Arrange: larger UUID B calls first
    let h = new_harness(10_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());
    let sess_b = session_for(user_b, Uuid::new_v4());

    h.manager
        .handle_signal(&sess_b, invite_body("call-b", conv))
        .await
        .unwrap();
    let _drained_ws = h.ws.take();
    let _drained_push = h.push.take_incoming();

    // Act: smaller UUID A calls 400ms later (< 500ms) -> A replaces B cleanly
    h.clock.set(Utc.timestamp_millis_opt(10_400).unwrap());
    h.manager
        .handle_signal(&sess_a, invite_body("call-a", conv))
        .await
        .unwrap();

    // Assert
    assert_eq!(h.manager.active_call_count(), 1);
    let frames = h.ws.take();
    let cancels: Vec<_> = frames
        .iter()
        .filter(|f| matches!(&f.payload.body, Some(wire_payload::Body::CallCancel(c)) if c.call_id == "call-b"))
        .collect();
    let invites: Vec<_> = frames
        .iter()
        .filter(|f| matches!(&f.payload.body, Some(wire_payload::Body::CallInvite(i)) if i.call_id == "call-a"))
        .collect();
    assert_eq!(cancels.len(), 2);
    assert_eq!(invites.len(), 1);
    assert_eq!(h.push.take_cancels().len(), 1);
    assert_eq!(h.push.take_incoming().len(), 1);
    assert!(h.recorder.take().is_empty());
}

#[tokio::test]
async fn call_busy_returned_when_callee_busy_or_outside_glare_window() {
    // Arrange
    let h = new_harness(10_000);
    let (user_a, user_b) = ordered_user_pair();
    let user_c = Uuid::from_u128(3);
    let room_ab = Uuid::new_v4();
    let other_room = Uuid::new_v4();
    h.rooms.register_direct(room_ab, user_a, user_b);
    h.rooms.register_direct(other_room, user_c, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());
    let sess_b = session_for(user_b, Uuid::new_v4());
    let sess_c = session_for(user_c, Uuid::new_v4());

    h.manager
        .handle_signal(&sess_a, invite_body("call-ab", room_ab))
        .await
        .unwrap();
    let _drained_ws = h.ws.take();

    // Act & Assert 1: outside 500ms glare window -> Busy
    h.clock.set(Utc.timestamp_millis_opt(10_500).unwrap());
    h.manager
        .handle_signal(&sess_b, invite_body("call-ba-late", room_ab))
        .await
        .unwrap();
    let frames_late = h.ws.take();
    assert!(matches!(
        &frames_late[0].payload.body,
        Some(wire_payload::Body::CallBusy(b)) if b.call_id == "call-ba-late"
    ));

    // Act & Assert 2: third user C calls busy B -> CallBusy, A-B call untouched
    h.manager
        .handle_signal(&sess_c, invite_body("call-cb", other_room))
        .await
        .unwrap();
    let frames_c = h.ws.take();
    assert_eq!(frames_c.len(), 1);
    assert_eq!(frames_c[0].priority, FramePriority::Control);
    assert!(matches!(
        &frames_c[0].payload.body,
        Some(wire_payload::Body::CallBusy(b)) if b.call_id == "call-cb"
    ));
    assert_eq!(h.manager.active_call_count(), 1);
}

#[tokio::test]
async fn answer_forwards_to_caller_and_suppresses_callee_siblings_via_ws_and_push() {
    // Arrange
    let h = new_harness(20_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let (dev_a, dev_b1, dev_b2) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());

    h.manager
        .handle_signal(&session_for(user_a, dev_a), invite_body("call-multi", conv))
        .await
        .unwrap();
    let _drained_ws = h.ws.take();

    // Act
    h.clock.set(Utc.timestamp_millis_opt(22_000).unwrap());
    let answer_payload = wire_payload::Body::CallAnswer(proto::CallAnswer {
        call_id: "call-multi".to_owned(),
        callee_device_id: String::new(),
        sdp_answer: "v=0\r\nanswer-sdp".to_owned(),
    });
    h.manager
        .handle_signal(&session_for(user_b, dev_b1), answer_payload.clone())
        .await
        .unwrap();
    let second_answer_err = h
        .manager
        .handle_signal(&session_for(user_b, dev_b2), answer_payload)
        .await
        .unwrap_err();

    // Assert
    let frames = h.ws.take();
    assert_eq!(frames.len(), 2);
    assert!(
        matches!(&frames[0].target, DeliveredTarget::Device(u, d) if *u == user_a && *d == dev_a)
    );
    assert!(matches!(
        &frames[1].target,
        DeliveredTarget::UserExcludingDevice(u, d) if *u == user_b && *d == dev_b1
    ));
    assert!(matches!(
        &frames[1].payload.body,
        Some(wire_payload::Body::CallAnsweredElsewhere(e))
            if e.call_id == "call-multi" && e.winning_device_id == dev_b1.to_string()
    ));

    let push_cancels = h.push.take_cancels();
    assert_eq!(push_cancels.len(), 1);
    assert_eq!(push_cancels[0].exclude_device_id, Some(dev_b1));
    assert_eq!(
        push_cancels[0].reason,
        CallCancelPushReason::AnsweredElsewhere {
            winning_device_id: dev_b1
        }
    );
    assert_eq!(second_answer_err.error_code(), ErrorCode::Conflict);
}

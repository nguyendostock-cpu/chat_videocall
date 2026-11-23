//! Deterministic unit tests for 1-1 P2P Call Signaling engine (`WP-15`, `US-017`, `US-006`).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use governor::clock::FakeRelativeClock;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::{AppError, ErrorCode};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::middleware::RateLimitState;
use crate::push::{
    CallCancelPushReason, CallCancelPushRequest, IncomingCallPushRequest, PushDispatchReport,
};
use crate::ws::{AuthenticatedSession, FramePriority};

use super::domain::resolve_glare_winner;
use super::manager::{CallSignalingDeps, CallSignalingManager};
use super::repo::{CallEventRecorder, DirectRoomChecker, PushPort, WsDeliverer};
use super::types::{
    CallEndOutcome, CallEventRecord, DirectRoomInfo, RecordedCallEvent, RedactedSignalSummary,
    ValidatedCallAnswer, ValidatedCallInvite, ValidatedIceCandidate, ValidatedIceRestart,
};

#[derive(Debug, Default)]
struct MockDirectRoomChecker {
    direct_rooms: Mutex<HashMap<Uuid, (Uuid, Uuid)>>,
    group_rooms: Mutex<HashSet<Uuid>>,
    blocks: Mutex<HashSet<(Uuid, Uuid)>>,
}

impl MockDirectRoomChecker {
    fn register_direct(&self, conv_id: Uuid, user_a: Uuid, user_b: Uuid) {
        self.direct_rooms
            .lock()
            .unwrap()
            .insert(conv_id, (user_a, user_b));
    }

    fn register_group(&self, conv_id: Uuid) {
        self.group_rooms.lock().unwrap().insert(conv_id);
    }

    fn add_block(&self, actor: Uuid, target: Uuid) {
        self.blocks.lock().unwrap().insert((actor, target));
    }
}

#[async_trait]
impl DirectRoomChecker for MockDirectRoomChecker {
    async fn verify_direct_call_allowed(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<DirectRoomInfo, AppError> {
        if self.group_rooms.lock().unwrap().contains(&conversation_id) {
            return Err(AppError::InvalidInput {
                message: "group calls not allowed in 1-1 engine".to_owned(),
            });
        }
        let pair = self
            .direct_rooms
            .lock()
            .unwrap()
            .get(&conversation_id)
            .copied()
            .ok_or(AppError::Forbidden)?;
        let peer_user_id = if pair.0 == caller_id {
            pair.1
        } else if pair.1 == caller_id {
            pair.0
        } else {
            return Err(AppError::Forbidden);
        };
        let blocks = self.blocks.lock().unwrap();
        if blocks.contains(&(caller_id, peer_user_id))
            || blocks.contains(&(peer_user_id, caller_id))
        {
            return Err(AppError::Forbidden);
        }
        Ok(DirectRoomInfo {
            conversation_id,
            peer_user_id,
            caller_display_name: "Caller".to_owned(),
        })
    }
}

#[derive(Debug, Clone)]
enum DeliveredTarget {
    User(Uuid),
    Device(Uuid, Uuid),
    UserExcludingDevice(Uuid, Uuid),
}

#[derive(Debug, Clone)]
struct RecordedWsFrame {
    target: DeliveredTarget,
    priority: FramePriority,
    payload: proto::WirePayload,
}

#[derive(Debug, Default)]
struct MockWsDeliverer {
    frames: Mutex<Vec<RecordedWsFrame>>,
}

impl MockWsDeliverer {
    fn take(&self) -> Vec<RecordedWsFrame> {
        std::mem::take(&mut *self.frames.lock().unwrap())
    }
}

impl WsDeliverer for MockWsDeliverer {
    fn send_to_user(
        &self,
        user_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        self.frames.lock().unwrap().push(RecordedWsFrame {
            target: DeliveredTarget::User(user_id),
            priority,
            payload: payload.clone(),
        });
        1
    }

    fn send_to_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        self.frames.lock().unwrap().push(RecordedWsFrame {
            target: DeliveredTarget::Device(user_id, device_id),
            priority,
            payload: payload.clone(),
        });
        1
    }

    fn send_to_user_excluding_device(
        &self,
        user_id: Uuid,
        exclude_device_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        self.frames.lock().unwrap().push(RecordedWsFrame {
            target: DeliveredTarget::UserExcludingDevice(user_id, exclude_device_id),
            priority,
            payload: payload.clone(),
        });
        1
    }
}

#[derive(Debug, Default)]
struct MockPushPort {
    incoming: Mutex<Vec<IncomingCallPushRequest>>,
    cancels: Mutex<Vec<CallCancelPushRequest>>,
}

impl MockPushPort {
    fn take_incoming(&self) -> Vec<IncomingCallPushRequest> {
        std::mem::take(&mut *self.incoming.lock().unwrap())
    }

    fn take_cancels(&self) -> Vec<CallCancelPushRequest> {
        std::mem::take(&mut *self.cancels.lock().unwrap())
    }
}

#[async_trait]
impl PushPort for MockPushPort {
    async fn send_incoming_call(&self, req: IncomingCallPushRequest) -> PushDispatchReport {
        self.incoming.lock().unwrap().push(req);
        PushDispatchReport {
            attempted: 1,
            delivered: 1,
            ..PushDispatchReport::default()
        }
    }

    async fn send_call_cancel(&self, req: CallCancelPushRequest) -> PushDispatchReport {
        self.cancels.lock().unwrap().push(req);
        PushDispatchReport {
            attempted: 1,
            delivered: 1,
            ..PushDispatchReport::default()
        }
    }
}

#[derive(Debug, Default)]
struct MockCallEventRecorder {
    next_seq: AtomicU64,
    records: Mutex<Vec<CallEventRecord>>,
}

impl MockCallEventRecorder {
    fn take(&self) -> Vec<CallEventRecord> {
        std::mem::take(&mut *self.records.lock().unwrap())
    }
}

#[async_trait]
impl CallEventRecorder for MockCallEventRecorder {
    async fn record_call_event(
        &self,
        event: &CallEventRecord,
    ) -> Result<RecordedCallEvent, AppError> {
        let seq_id = self.next_seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.records.lock().unwrap().push(event.clone());
        Ok(RecordedCallEvent {
            conversation_id: event.conversation_id,
            server_msg_id: Uuid::now_v7(),
            client_msg_id: Uuid::now_v7(),
            timeline_epoch: 1,
            seq_id,
            created_at_ms: event.ended_at_ms,
        })
    }
}

struct TestHarness {
    manager: CallSignalingManager,
    rooms: Arc<MockDirectRoomChecker>,
    ws: Arc<MockWsDeliverer>,
    push: Arc<MockPushPort>,
    recorder: Arc<MockCallEventRecorder>,
    clock: Arc<FixedClock>,
}

fn new_harness(start_ms: i64) -> TestHarness {
    let rooms = Arc::new(MockDirectRoomChecker::default());
    let rate_limiter = Arc::new(RateLimitState::with_clock(
        FakeRelativeClock::default(),
        1_000,
    ));
    let ws = Arc::new(MockWsDeliverer::default());
    let push = Arc::new(MockPushPort::default());
    let recorder = Arc::new(MockCallEventRecorder::default());
    let clock = Arc::new(FixedClock::new(Utc.timestamp_millis_opt(start_ms).unwrap()));
    let manager = CallSignalingManager::new(CallSignalingDeps::with_default_timeout(
        rooms.clone(),
        rate_limiter,
        ws.clone(),
        push.clone(),
        recorder.clone(),
        clock.clone(),
    ));
    TestHarness {
        manager,
        rooms,
        ws,
        push,
        recorder,
        clock,
    }
}

fn session_for(user_id: Uuid, device_id: Uuid) -> AuthenticatedSession {
    AuthenticatedSession {
        conn_id: Uuid::new_v4(),
        user_id,
        device_id,
        session_ver: 1,
        supports_zstd: true,
        protocol_version: 1,
        platform: proto::Platform::Linux,
        app_version: "0.2.0".to_owned(),
    }
}

fn invite_body(call_id: &str, conv_id: Uuid) -> wire_payload::Body {
    wire_payload::Body::CallInvite(proto::CallInvite {
        call_id: call_id.to_owned(),
        conversation_id: conv_id.to_string(),
        caller_user_id: String::new(),
        caller_device_id: String::new(),
        media_kind: proto::CallMediaKind::Video as i32,
        sdp_offer: "v=0\r\no=- 1 2 IN IP4 198.51.100.10\r\n".to_owned(),
        created_at_ms: 0,
    })
}

fn ordered_user_pair() -> (Uuid, Uuid) {
    let u1 = Uuid::from_u128(1);
    let u2 = Uuid::from_u128(2);
    assert!(u1 < u2);
    (u1, u2)
}

#[tokio::test]
async fn invite_enforces_direct_room_blocks_and_gcra_5_per_minute() {
    let h = new_harness(1_760_000_000_000);
    let (alice, bob) = ordered_user_pair();
    let alice_sess = session_for(alice, Uuid::new_v4());
    let direct_room = Uuid::new_v4();
    let group_room = Uuid::new_v4();
    h.rooms.register_direct(direct_room, alice, bob);
    h.rooms.register_group(group_room);

    // Group room rejected
    let err = h
        .manager
        .handle_signal(&alice_sess, invite_body("c-grp", group_room))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::InvalidInput);

    // Blocked peer rejected
    h.rooms.add_block(bob, alice);
    let err = h
        .manager
        .handle_signal(&alice_sess, invite_body("c-blk", direct_room))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::Forbidden);

    // Fresh harness for GCRA 5/min/user check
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
    let _ = h.ws.take();
    let _ = h.push.take_incoming();

    // B calls A 250ms later (< 500ms) -> A's existing call wins!
    h.clock.set(Utc.timestamp_millis_opt(10_250).unwrap());
    h.manager
        .handle_signal(&sess_b, invite_body("call-b", conv))
        .await
        .unwrap();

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
    let h = new_harness(10_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());
    let sess_b = session_for(user_b, Uuid::new_v4());

    // Larger UUID B calls first
    h.manager
        .handle_signal(&sess_b, invite_body("call-b", conv))
        .await
        .unwrap();
    let _ = h.ws.take();
    let _ = h.push.take_incoming();

    // Smaller UUID A calls 400ms later (< 500ms) -> A replaces B cleanly
    h.clock.set(Utc.timestamp_millis_opt(10_400).unwrap());
    h.manager
        .handle_signal(&sess_a, invite_body("call-a", conv))
        .await
        .unwrap();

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
    let _ = h.ws.take();

    // Outside 500ms glare window -> Busy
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

    // Third user C calls busy B -> CallBusy, A-B call untouched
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
    let h = new_harness(20_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let (dev_a, dev_b1, dev_b2) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());

    h.manager
        .handle_signal(&session_for(user_a, dev_a), invite_body("call-multi", conv))
        .await
        .unwrap();
    let _ = h.ws.take();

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

    let err = h
        .manager
        .handle_signal(&session_for(user_b, dev_b2), answer_payload)
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::Conflict);
}

#[tokio::test]
async fn timeout_45s_emits_call_timeout_push_cancel_and_missed_call_event() {
    let h = new_harness(100_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());

    h.manager
        .handle_signal(&sess_a, invite_body("call-miss", conv))
        .await
        .unwrap();
    let _ = h.ws.take();

    h.clock.set(Utc.timestamp_millis_opt(144_999).unwrap());
    assert_eq!(h.manager.sweep_expired_ringing().await, 0);

    h.clock.set(Utc.timestamp_millis_opt(145_000).unwrap());
    assert_eq!(h.manager.sweep_expired_ringing().await, 1);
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
    let h = new_harness(50_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());
    let sess_b = session_for(user_b, Uuid::new_v4());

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
    let h = new_harness(50_000);
    let (user_a, user_b) = ordered_user_pair();
    let conv = Uuid::new_v4();
    h.rooms.register_direct(conv, user_a, user_b);
    let sess_a = session_for(user_a, Uuid::new_v4());
    let sess_b = session_for(user_b, Uuid::new_v4());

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

    let records = h.recorder.take();
    assert_eq!(records.len(), 1);
    assert_eq!(
        (records[0].outcome, records[0].duration_secs),
        (CallEndOutcome::Completed, 63)
    );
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

#[tokio::test]
async fn control_priority_relay_routes_media_signals_and_blocks_intruder() {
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
    let _ = h.ws.take();

    let [ringing, ice, restart, media] = sample_relay_bodies("call-relay");
    h.manager.handle_signal(&sess_b, ringing).await.unwrap();
    h.manager.handle_signal(&sess_a, ice).await.unwrap();
    h.manager.handle_signal(&sess_a, restart).await.unwrap();
    h.manager.handle_signal(&sess_a, media).await.unwrap();

    let frames = h.ws.take();
    assert_eq!(frames.len(), 4);
    assert!(frames.iter().all(|f| f.priority == FramePriority::Control));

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
    assert_eq!(err.error_code(), ErrorCode::Forbidden);
}

#[test]
fn zero_pii_debug_redacts_sdp_and_ice_candidate_ips() {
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

    let combined = format!(
        "{:?} {:?} {parsed_invite:?} {parsed_answer:?} {parsed_ice:?} {parsed_restart:?}",
        RedactedSignalSummary(&ice_body),
        RedactedSignalSummary(&restart_body),
    );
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
    let _ = h.ws.take();

    // Act 1: caller gets 0; callee wake reconnect gets full CallInvite + SDP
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

    // Act 2: after CallAnswer, pending_sdp_offer is cleared and replay returns 0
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
    let _ = h.ws.take();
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
    let _ = h.ws.take();

    // Act: advance past 45s ring timeout -> replay returns 0 even before sweeper runs
    h.clock.set(Utc.timestamp_millis_opt(95_000).unwrap());
    let replayed = h.manager.replay_ringing_invite_for_session(&sess_b);
    let mgr_debug = format!("{:?}", h.manager);

    // Assert
    assert_eq!(replayed, 0);
    assert!(h.ws.take().is_empty());
    assert!(!mgr_debug.contains("198.51.100.10"));
}

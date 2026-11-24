//! Shared mock ports and test harness builders for 1-1 P2P call signaling unit tests.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use governor::clock::FakeRelativeClock;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::middleware::RateLimitState;
use crate::push::{CallCancelPushRequest, IncomingCallPushRequest, PushDispatchReport};
use crate::ws::{AuthenticatedSession, FramePriority};

use super::super::manager::{CallSignalingDeps, CallSignalingManager};
use super::super::repo::{CallEventRecorder, DirectRoomChecker, PushPort, WsDeliverer};
use super::super::types::{CallEventRecord, DirectRoomInfo, RecordedCallEvent};

#[derive(Debug, Default)]
pub(super) struct MockDirectRoomChecker {
    direct_rooms: Mutex<HashMap<Uuid, (Uuid, Uuid)>>,
    group_rooms: Mutex<HashSet<Uuid>>,
    blocks: Mutex<HashSet<(Uuid, Uuid)>>,
}

impl MockDirectRoomChecker {
    pub(super) fn register_direct(&self, conv_id: Uuid, user_a: Uuid, user_b: Uuid) {
        self.direct_rooms
            .lock()
            .unwrap()
            .insert(conv_id, (user_a, user_b));
    }

    pub(super) fn register_group(&self, conv_id: Uuid) {
        self.group_rooms.lock().unwrap().insert(conv_id);
    }

    pub(super) fn add_block(&self, actor: Uuid, target: Uuid) {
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
pub(super) enum DeliveredTarget {
    User(Uuid),
    Device(Uuid, Uuid),
    UserExcludingDevice(Uuid, Uuid),
}

#[derive(Debug, Clone)]
pub(super) struct RecordedWsFrame {
    pub(super) target: DeliveredTarget,
    pub(super) priority: FramePriority,
    pub(super) payload: proto::WirePayload,
}

#[derive(Debug, Default)]
pub(super) struct MockWsDeliverer {
    frames: Mutex<Vec<RecordedWsFrame>>,
}

impl MockWsDeliverer {
    pub(super) fn take(&self) -> Vec<RecordedWsFrame> {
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
pub(super) struct MockPushPort {
    incoming: Mutex<Vec<IncomingCallPushRequest>>,
    cancels: Mutex<Vec<CallCancelPushRequest>>,
}

impl MockPushPort {
    pub(super) fn take_incoming(&self) -> Vec<IncomingCallPushRequest> {
        std::mem::take(&mut *self.incoming.lock().unwrap())
    }

    pub(super) fn take_cancels(&self) -> Vec<CallCancelPushRequest> {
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
pub(super) struct MockCallEventRecorder {
    next_seq: AtomicU64,
    records: Mutex<Vec<CallEventRecord>>,
}

impl MockCallEventRecorder {
    pub(super) fn take(&self) -> Vec<CallEventRecord> {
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

pub(super) struct TestHarness {
    pub(super) manager: CallSignalingManager,
    pub(super) rooms: Arc<MockDirectRoomChecker>,
    pub(super) ws: Arc<MockWsDeliverer>,
    pub(super) push: Arc<MockPushPort>,
    pub(super) recorder: Arc<MockCallEventRecorder>,
    pub(super) clock: Arc<FixedClock>,
}

pub(super) fn new_harness(start_ms: i64) -> TestHarness {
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

pub(super) fn session_for(user_id: Uuid, device_id: Uuid) -> AuthenticatedSession {
    AuthenticatedSession {
        conn_id: Uuid::new_v4(),
        user_id,
        device_id,
        session_ver: 1,
        supports_zstd: true,
        protocol_version: 1,
        platform: proto::Platform::Linux,
        app_version: "0.2.0".to_owned(),
        capabilities: crate::ws::session::SessionCapabilities::default(),
    }
}

pub(super) fn invite_body(call_id: &str, conv_id: Uuid) -> wire_payload::Body {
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

pub(super) fn ordered_user_pair() -> (Uuid, Uuid) {
    let u1 = Uuid::from_u128(1);
    let u2 = Uuid::from_u128(2);
    assert!(u1 < u2);
    (u1, u2)
}

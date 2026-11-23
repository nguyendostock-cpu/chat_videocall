//! Deterministic in-memory mock doubles shared by Phase 3 SFU signaling unit tests (`WP-24`).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_sfu_node::{
    SfuControlAction, SfuControlEnvelope, SfuControlOutcome, SfuEmittedEvent, SfuError,
    SfuEventKind, SfuHealthStatus, SfuMediaBackend, SfuRoomSpec, SfuRoomSummary,
};

use crate::push::{CallCancelPushRequest, IncomingCallPushRequest, PushDispatchReport};
use crate::ws::FramePriority;

use super::repo::{CallEventRecorder, DirectRoomChecker, PushPort, WsDeliverer};
use super::types::{CallEventRecord, DirectRoomInfo, RecordedCallEvent};

#[derive(Debug, Default)]
pub(super) struct MockDirectRoomChecker {
    direct_rooms: Mutex<HashMap<Uuid, (Uuid, Uuid)>>,
}

impl MockDirectRoomChecker {
    pub(super) fn register_direct(&self, conv_id: Uuid, user_a: Uuid, user_b: Uuid) {
        self.direct_rooms
            .lock()
            .unwrap()
            .insert(conv_id, (user_a, user_b));
    }
}

#[async_trait]
impl DirectRoomChecker for MockDirectRoomChecker {
    async fn verify_direct_call_allowed(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<DirectRoomInfo, AppError> {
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
        Ok(DirectRoomInfo {
            conversation_id,
            peer_user_id,
            caller_display_name: "Alice".to_owned(),
        })
    }
}

#[derive(Debug, Clone)]
pub(super) enum DeliveredTarget {
    User(Uuid),
    Device(Uuid, Uuid),
    UserExcludingDevice(Uuid, Uuid),
}

impl DeliveredTarget {
    pub(super) fn user_id(&self) -> Uuid {
        match *self {
            Self::User(u) | Self::Device(u, _) | Self::UserExcludingDevice(u, _) => u,
        }
    }

    pub(super) fn device_id(&self) -> Option<Uuid> {
        match *self {
            Self::Device(_, d) | Self::UserExcludingDevice(_, d) => Some(d),
            Self::User(_) => None,
        }
    }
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
}

#[async_trait]
impl CallEventRecorder for MockCallEventRecorder {
    async fn record_call_event(
        &self,
        event: &CallEventRecord,
    ) -> Result<RecordedCallEvent, AppError> {
        let seq_id = self.next_seq.fetch_add(1, Ordering::SeqCst) + 1;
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

#[derive(Debug, Default)]
pub(super) struct MockSfuBackend {
    rooms: Mutex<HashMap<String, SfuRoomSummary>>,
    kicked: Mutex<HashSet<(String, Uuid)>>,
    evicted_devices: Mutex<Vec<(Uuid, Uuid)>>,
    allocate_calls: AtomicU64,
    close_calls: AtomicU64,
    fail_allocate_capacity: Mutex<bool>,
}

impl MockSfuBackend {
    pub(super) fn allocate_count(&self) -> u64 {
        self.allocate_calls.load(Ordering::SeqCst)
    }

    pub(super) fn close_count(&self) -> u64 {
        self.close_calls.load(Ordering::SeqCst)
    }

    pub(super) fn set_fail_allocate_capacity(&self, fail: bool) {
        *self.fail_allocate_capacity.lock().unwrap() = fail;
    }

    pub(super) fn evicted_devices(&self) -> Vec<(Uuid, Uuid)> {
        self.evicted_devices.lock().unwrap().clone()
    }
}

#[async_trait]
impl SfuMediaBackend for MockSfuBackend {
    async fn health_check(&self) -> Result<SfuHealthStatus, SfuError> {
        Ok(SfuHealthStatus {
            healthy: true,
            active_workers: 2,
            active_rooms: self.rooms.lock().unwrap().len(),
            active_participants: 0,
        })
    }

    async fn allocate_room(&self, spec: SfuRoomSpec) -> Result<SfuRoomSummary, SfuError> {
        self.allocate_calls.fetch_add(1, Ordering::SeqCst);
        if *self.fail_allocate_capacity.lock().unwrap() {
            return Err(SfuError::RoomCapacityReached {
                room_id: spec.room_id,
                max_participants: spec.max_participants,
            });
        }
        let summary = SfuRoomSummary {
            room_id: spec.room_id.clone(),
            conversation_id: spec.conversation_id,
            participant_count: 0,
            active_producers: 0,
            worker_id: 0,
            created_at_unix_secs: spec.created_at_unix_secs,
        };
        self.rooms
            .lock()
            .unwrap()
            .insert(spec.room_id, summary.clone());
        Ok(summary)
    }

    async fn handle_control(&self, cmd: SfuControlEnvelope) -> Result<SfuControlOutcome, SfuError> {
        if self
            .kicked
            .lock()
            .unwrap()
            .contains(&(cmd.room_id.clone(), cmd.user_id))
        {
            return Err(SfuError::PeerKicked {
                room_id: cmd.room_id,
                user_id: cmd.user_id,
            });
        }
        let mut events = Vec::new();
        if cmd.action == SfuControlAction::Join {
            if let Some(r) = self.rooms.lock().unwrap().get_mut(&cmd.room_id) {
                r.participant_count = r.participant_count.saturating_add(1);
            }
            events.push(SfuEmittedEvent {
                room_id: cmd.room_id.clone(),
                kind: SfuEventKind::MediaReady,
                peer_user_id: cmd.user_id,
                json_payload: br#"{"ready":true}"#.to_vec(),
            });
            events.push(SfuEmittedEvent {
                room_id: cmd.room_id.clone(),
                kind: SfuEventKind::PeerJoined,
                peer_user_id: cmd.user_id,
                json_payload: Vec::new(),
            });
        } else if cmd.action == SfuControlAction::Leave {
            if let Some(r) = self.rooms.lock().unwrap().get_mut(&cmd.room_id) {
                r.participant_count = r.participant_count.saturating_sub(1);
            }
            events.push(SfuEmittedEvent {
                room_id: cmd.room_id.clone(),
                kind: SfuEventKind::PeerLeft,
                peer_user_id: cmd.user_id,
                json_payload: Vec::new(),
            });
        }
        Ok(SfuControlOutcome {
            room_id: cmd.room_id,
            action: cmd.action,
            json_result: br#"{"ok":true}"#.to_vec(),
            events,
        })
    }

    async fn kick_participant(
        &self,
        room_id: &str,
        user_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        self.kicked
            .lock()
            .unwrap()
            .insert((room_id.to_owned(), user_id));
        if let Some(r) = self.rooms.lock().unwrap().get_mut(room_id) {
            r.participant_count = r.participant_count.saturating_sub(1);
        }
        Ok(vec![SfuEmittedEvent {
            room_id: room_id.to_owned(),
            kind: SfuEventKind::PeerKicked,
            peer_user_id: user_id,
            json_payload: br#"{"reason":"REMOVED_FROM_GROUP"}"#.to_vec(),
        }])
    }

    async fn close_room(&self, room_id: &str) -> Result<(), SfuError> {
        self.close_calls.fetch_add(1, Ordering::SeqCst);
        self.rooms.lock().unwrap().remove(room_id);
        Ok(())
    }

    async fn reap_empty_rooms(
        &self,
        _now_unix_secs: i64,
        _empty_timeout_secs: u64,
    ) -> Result<Vec<String>, SfuError> {
        let mut guard = self.rooms.lock().unwrap();
        let reaped: Vec<String> = guard
            .iter()
            .filter(|(_, r)| r.participant_count <= 1)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &reaped {
            guard.remove(id);
        }
        Ok(reaped)
    }

    async fn list_rooms(&self) -> Result<Vec<SfuRoomSummary>, SfuError> {
        Ok(self.rooms.lock().unwrap().values().cloned().collect())
    }

    async fn evict_device_session(
        &self,
        user_id: Uuid,
        device_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        self.evicted_devices
            .lock()
            .unwrap()
            .push((user_id, device_id));
        let mut guard = self.rooms.lock().unwrap();
        let room_ids: Vec<String> = guard.keys().cloned().collect();
        for room in guard.values_mut() {
            room.participant_count = room.participant_count.saturating_sub(1);
        }
        drop(guard);
        Ok(room_ids
            .into_iter()
            .map(|room_id| SfuEmittedEvent {
                room_id,
                kind: SfuEventKind::PeerLeft,
                peer_user_id: user_id,
                json_payload: br#"{"reason":"SESSION_REVOKED"}"#.to_vec(),
            })
            .collect())
    }
}

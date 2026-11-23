//! Smoke test verifying `chat-sfu-node` scaffold traits, policy bounds, and RTP header view.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use uuid::Uuid;

use chat_sfu_node::backend::{
    SfuControlEnvelope, SfuControlOutcome, SfuEmittedEvent, SfuError, SfuEventKind,
    SfuHealthStatus, SfuMediaBackend, SfuRoomSpec, SfuRoomSummary,
};
use chat_sfu_node::metrics::SfuMetricsSnapshot;
use chat_sfu_node::room::RoomCapacityPolicy;
use chat_sfu_node::router::{UdpPortRange, parse_rtp_fixed_header};
use chat_sfu_node::svc::SvcLayerTier;

#[derive(Debug, Default)]
struct MockSfuBackend {
    rooms: Mutex<HashMap<String, SfuRoomSummary>>,
}

#[async_trait]
impl SfuMediaBackend for MockSfuBackend {
    async fn health_check(&self) -> Result<SfuHealthStatus, SfuError> {
        let count = self.rooms.lock().map(|g| g.len()).unwrap_or(0);
        Ok(SfuHealthStatus {
            healthy: true,
            active_workers: 2,
            active_rooms: count,
            active_participants: 0,
        })
    }

    async fn allocate_room(&self, spec: SfuRoomSpec) -> Result<SfuRoomSummary, SfuError> {
        let summary = SfuRoomSummary {
            room_id: spec.room_id.clone(),
            conversation_id: spec.conversation_id,
            participant_count: 0,
            active_producers: 0,
            worker_id: 0,
            created_at_unix_secs: spec.created_at_unix_secs,
        };
        if let Ok(mut guard) = self.rooms.lock() {
            guard.insert(spec.room_id, summary.clone());
        }
        Ok(summary)
    }

    async fn handle_control(&self, cmd: SfuControlEnvelope) -> Result<SfuControlOutcome, SfuError> {
        Ok(SfuControlOutcome {
            room_id: cmd.room_id,
            action: cmd.action,
            json_result: b"{}".to_vec(),
            events: Vec::new(),
        })
    }

    async fn kick_participant(
        &self,
        room_id: &str,
        user_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        Ok(vec![SfuEmittedEvent {
            room_id: room_id.to_owned(),
            kind: SfuEventKind::PeerKicked,
            peer_user_id: user_id,
            json_payload: Vec::new(),
        }])
    }

    async fn close_room(&self, room_id: &str) -> Result<(), SfuError> {
        if let Ok(mut guard) = self.rooms.lock() {
            guard.remove(room_id);
        }
        Ok(())
    }

    async fn reap_empty_rooms(
        &self,
        _now_unix_secs: i64,
        _empty_timeout_secs: u64,
    ) -> Result<Vec<String>, SfuError> {
        Ok(Vec::new())
    }

    async fn list_rooms(&self) -> Result<Vec<SfuRoomSummary>, SfuError> {
        let rooms = self
            .rooms
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default();
        Ok(rooms)
    }
}

#[tokio::test]
async fn smoke_sfu_backend_trait_and_router_primitives_work() {
    // Arrange
    let backend = MockSfuBackend::default();
    let policy = RoomCapacityPolicy::default();
    let ports = UdpPortRange::new(40_000, 49_999).expect("valid port range");
    let rtp_packet = [
        0x80_u8, 0xE0, 0x04, 0xD2, 0x00, 0x00, 0x03, 0xE8, 0xDE, 0xAD, 0xBE, 0xEF, 0xAA, 0xBB,
    ];

    // Act
    policy.validate().expect("default policy valid");
    let summary = backend
        .allocate_room(SfuRoomSpec {
            room_id: "room-smoke".to_owned(),
            conversation_id: Uuid::now_v7(),
            max_participants: policy.max_participants_per_room,
            created_at_unix_secs: 1_763_900_000,
        })
        .await
        .expect("allocate room");
    let health = backend.health_check().await.expect("health check");
    let rtp_view = parse_rtp_fixed_header(&rtp_packet).expect("valid rtp fixed header");
    SfuMetricsSnapshot::default().record_gauges();

    // Assert
    assert_eq!(summary.room_id, "room-smoke");
    assert_eq!(health.active_rooms, 1);
    assert_eq!(ports.len(), 10_000);
    assert_eq!(rtp_view.sequence_number, 1234);
    assert_eq!(rtp_view.ssrc, 0xDEAD_BEEF);
    assert!(rtp_view.marker);
    assert_eq!(SvcLayerTier::High720p.to_layer_selection().spatial, 2);
}

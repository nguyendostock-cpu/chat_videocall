//! Integration tests for SFU room capacity, participant kick, empty-room reaping, and worker restart.

mod support;

use std::time::{Duration, Instant};

use uuid::Uuid;

use chat_common::error::ErrorCode;
use chat_sfu_node::backend::{
    SfuControlAction, SfuControlEnvelope, SfuError, SfuEventKind, SfuMediaBackend, SfuRoomSpec,
};
use chat_sfu_node::room::{DEFAULT_MAX_PARTICIPANTS_PER_ROOM, DEFAULT_MAX_ROOMS};

use support::{create_and_connect_udp_transport, join_peer, make_backend, produce_video};

#[tokio::test]
async fn room_capacity_enforces_16_peers_and_10_rooms_returning_room_capacity_reached() {
    // Arrange
    let now = 1_763_900_000_i64;
    let (backend, _clock) = make_backend(now, 2).expect("backend");

    // Act & Assert: 10 rooms succeed, 11th fails with RoomCapacityReached
    for i in 0..DEFAULT_MAX_ROOMS {
        backend
            .allocate_room(SfuRoomSpec {
                room_id: format!("cap-room-{i}"),
                conversation_id: Uuid::now_v7(),
                max_participants: DEFAULT_MAX_PARTICIPANTS_PER_ROOM,
                created_at_unix_secs: now,
            })
            .await
            .expect("allocate within 10 cap");
    }
    let room_11_err = backend
        .allocate_room(SfuRoomSpec {
            room_id: "cap-room-10".to_owned(),
            conversation_id: Uuid::now_v7(),
            max_participants: 16,
            created_at_unix_secs: now,
        })
        .await
        .expect_err("11th room must fail");
    assert_eq!(room_11_err.error_code(), ErrorCode::RoomCapacityReached);

    // Act & Assert: 16 peers succeed, 17th fails with RoomCapacityReached
    for _ in 0..16 {
        join_peer(&backend, "cap-room-0", Uuid::now_v7(), Uuid::now_v7(), now)
            .await
            .expect("peer within 16 cap");
    }
    let peer_17_err = join_peer(&backend, "cap-room-0", Uuid::now_v7(), Uuid::now_v7(), now)
        .await
        .expect_err("17th peer must fail");
    assert!(matches!(
        peer_17_err,
        SfuError::RoomCapacityReached {
            max_participants: 16,
            ..
        }
    ));
    assert_eq!(peer_17_err.error_code(), ErrorCode::RoomCapacityReached);
}

#[tokio::test]
async fn kick_participant_tears_down_media_under_3s_and_blocks_reconnect() {
    // Arrange
    let now = 1_763_900_000_i64;
    let (backend, _clock) = make_backend(now, 2).expect("backend");
    let room_id = "room-kick";
    backend
        .allocate_room(SfuRoomSpec {
            room_id: room_id.to_owned(),
            conversation_id: Uuid::now_v7(),
            max_participants: 16,
            created_at_unix_secs: now,
        })
        .await
        .expect("alloc");

    let (u_stay, d_stay) = (Uuid::now_v7(), Uuid::now_v7());
    let (u_kick, d_kick) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(&backend, room_id, u_stay, d_stay, now)
        .await
        .expect("join stay");
    join_peer(&backend, room_id, u_kick, d_kick, now)
        .await
        .expect("join kick");

    let (t_kick, _) =
        create_and_connect_udp_transport(&backend, room_id, u_kick, d_kick, "send", None)
            .await
            .expect("kick transport");
    let (_pid, prod_events) = produce_video(&backend, room_id, u_kick, d_kick, t_kick, 0x5555_0001)
        .await
        .expect("produce kick");
    assert_eq!(prod_events, vec![SfuEventKind::NewProducer]);

    // Act
    let start = Instant::now();
    let events = backend
        .kick_participant(room_id, u_kick)
        .await
        .expect("kick");
    let elapsed = start.elapsed();
    let reconnect_err = join_peer(&backend, room_id, u_kick, d_kick, now + 5)
        .await
        .expect_err("kicked peer must be blocked from reconnecting");

    // Assert
    assert!(elapsed < Duration::from_secs(3));
    let kinds: Vec<SfuEventKind> = events.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&SfuEventKind::ProducerClosed));
    assert!(kinds.contains(&SfuEventKind::PeerKicked));
    assert!(matches!(
        reconnect_err,
        SfuError::PeerKicked { user_id, .. } if user_id == u_kick
    ));
    assert_eq!(reconnect_err.error_code(), ErrorCode::Forbidden);
}

#[tokio::test]
async fn empty_room_reaper_closes_single_peer_room_after_60s_with_fixed_clock() {
    // Arrange
    let now = 1_763_900_000_i64;
    let (backend, clock) = make_backend(now, 2).expect("backend");
    let room_id = "room-reap-60s";
    backend
        .allocate_room(SfuRoomSpec {
            room_id: room_id.to_owned(),
            conversation_id: Uuid::now_v7(),
            max_participants: 16,
            created_at_unix_secs: now,
        })
        .await
        .expect("alloc");

    let (u1, d1) = (Uuid::now_v7(), Uuid::now_v7());
    let (u2, d2) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(&backend, room_id, u1, d1, now)
        .await
        .expect("join 1");
    join_peer(&backend, room_id, u2, d2, now)
        .await
        .expect("join 2");

    // Act
    clock.advance_secs(10);
    backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id: u2,
            device_id: d2,
            action: SfuControlAction::Leave,
            json_params: Vec::new(),
        })
        .await
        .expect("leave");
    let early = backend
        .reap_empty_rooms(now + 69, 60)
        .await
        .expect("reap 59s");
    let reaped = backend
        .reap_empty_rooms(now + 70, 60)
        .await
        .expect("reap 60s");

    // Assert
    assert!(early.is_empty());
    assert_eq!(reaped, vec![room_id.to_owned()]);
    assert!(backend.list_rooms().await.expect("list").is_empty());
}

#[tokio::test]
async fn worker_restart_recovers_within_5s_and_emits_bounded_reconnect_media() {
    // Arrange
    let now = 1_763_900_000_i64;
    let (backend, _clock) = make_backend(now, 2).expect("backend");
    for i in 0..4 {
        backend
            .allocate_room(SfuRoomSpec {
                room_id: format!("restart-room-{i}"),
                conversation_id: Uuid::now_v7(),
                max_participants: 16,
                created_at_unix_secs: now,
            })
            .await
            .expect("alloc");
    }

    // Act
    let start = Instant::now();
    let notices = backend.restart_worker(0).await.expect("restart worker 0");
    let elapsed = start.elapsed();
    let health = backend.health_check().await.expect("health");

    // Assert
    assert!(elapsed <= Duration::from_secs(5));
    assert_eq!(notices.len(), 2);
    for notice in &notices {
        assert!(notice.jitter_ms <= 2_500);
        assert_eq!(notice.reason, "SFU_WORKER_RESTART");
    }
    assert!(health.healthy);
    assert_eq!(health.active_workers, 2);
    assert_eq!(health.active_rooms, 4);
}

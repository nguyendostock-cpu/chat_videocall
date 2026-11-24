//! End-to-end integration tests for `CLOSE_PRODUCER` (10th SFU control action, anti-BOLA,
//! live UDP forwarding teardown without leaving room) and `RegionMediaDirectory` failover `<= 30s`.

mod support;

use std::error::Error;
use std::net::SocketAddr;

use serde_json::{Value, json};
use tokio::net::UdpSocket;
use uuid::Uuid;

use chat_sfu_node::backend::{
    SfuControlAction, SfuControlEnvelope, SfuControlOutcome, SfuError, SfuEventKind,
    SfuMediaBackend as _, SfuRoomSpec, SfuRouterBackend,
};
use chat_sfu_node::region::{
    RegionEndpoint, RegionHealthStatus, RegionMediaDirectory, RegionRoutingPolicy,
};

use support::{
    bind_and_consume, bind_loopback_udp, build_srtp_packet, create_and_connect_udp_transport,
    join_peer, make_backend, parse_uuid_field, produce_video, recv_udp_packet,
};

struct AliceMediaSetup {
    user_id: Uuid,
    device_id: Uuid,
    sock: UdpSocket,
    sfu_addr: SocketAddr,
    cam_pid: Uuid,
    screen_pid: Uuid,
}

async fn setup_alice_camera_and_screen(
    backend: &SfuRouterBackend,
    room_id: &str,
    now: i64,
) -> Result<AliceMediaSetup, Box<dyn Error>> {
    backend
        .allocate_room(SfuRoomSpec {
            room_id: room_id.to_owned(),
            conversation_id: Uuid::now_v7(),
            max_participants: 8,
            created_at_unix_secs: now,
        })
        .await?;
    let (user_id, device_id) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(backend, room_id, user_id, device_id, now).await?;
    let sock = bind_loopback_udp().await?;
    let (tid, sfu_addr) = create_and_connect_udp_transport(
        backend,
        room_id,
        user_id,
        device_id,
        "send",
        Some(sock.local_addr()?),
    )
    .await?;
    let (cam_pid, _) = produce_video(backend, room_id, user_id, device_id, tid, 1001).await?;
    let screen_params = serde_json::to_vec(&json!({
        "transport_id": tid,
        "kind": "video",
        "ssrc": 1002,
        "source_kind": "screen_share"
    }))?;
    let screen_out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::Produce,
            json_params: screen_params,
        })
        .await?;
    let screen_pid = parse_uuid_field(&screen_out.json_result, "producer_id")?;
    Ok(AliceMediaSetup {
        user_id,
        device_id,
        sock,
        sfu_addr,
        cam_pid,
        screen_pid,
    })
}

async fn close_producer_cmd(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    producer_id: Uuid,
) -> Result<SfuControlOutcome, SfuError> {
    let json_params =
        serde_json::to_vec(&json!({ "producer_id": producer_id })).map_err(|err| {
            SfuError::Internal {
                message: err.to_string(),
            }
        })?;
    backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::CloseProducer,
            json_params,
        })
        .await
}

fn assert_screen_closed_outcome(outcome: &SfuControlOutcome, screen_pid: Uuid) {
    assert_eq!(outcome.action, SfuControlAction::CloseProducer);
    let parsed_res = serde_json::from_slice::<Value>(&outcome.json_result);
    assert!(parsed_res.is_ok());
    if let Ok(res_json) = parsed_res {
        assert_eq!(res_json.get("closed"), Some(&json!(true)));
        assert_eq!(res_json.get("kind"), Some(&json!("video")));
        assert_eq!(res_json.get("source_kind"), Some(&json!("screen_share")));
    }
    assert_eq!(outcome.events.len(), 1);
    if let Some(evt) = outcome.events.first() {
        assert_eq!(evt.kind, SfuEventKind::ProducerClosed);
        let parsed_evt = serde_json::from_slice::<Value>(&evt.json_payload);
        assert!(parsed_evt.is_ok());
        if let Ok(evt_json) = parsed_evt {
            assert_eq!(evt_json.get("producer_id"), Some(&json!(screen_pid)));
            assert_eq!(evt_json.get("kind"), Some(&json!("video")));
            assert_eq!(evt_json.get("source_kind"), Some(&json!("screen_share")));
        }
    }
}

async fn verify_post_close_forwarding(
    alice: &AliceMediaSetup,
    bob_cam_sock: &UdpSocket,
    charlie_scr_sock: &UdpSocket,
) -> Result<(), Box<dyn Error>> {
    let screen_pkt = build_srtp_packet(1002, 2, 12, 0, 0, b"opaque-screen-2");
    alice.sock.send_to(&screen_pkt, alice.sfu_addr).await?;
    let cam_pkt = build_srtp_packet(1001, 1, 10, 0, 0, b"opaque-camera-1");
    alice.sock.send_to(&cam_pkt, alice.sfu_addr).await?;
    assert!(recv_udp_packet(charlie_scr_sock).await.is_none());
    assert_eq!(
        recv_udp_packet(bob_cam_sock).await.as_deref(),
        Some(cam_pkt.as_slice())
    );
    Ok(())
}

#[tokio::test]
async fn close_producer_stops_closed_track_forwarding_emits_event_and_keeps_peer_in_room() {
    // Arrange
    let now = 1_750_000_000_i64;
    let (backend, _clock) = make_backend(now, 1).expect("make_backend");
    let room_id = "room-close-producer";
    let alice = setup_alice_camera_and_screen(&backend, room_id, now)
        .await
        .unwrap();
    let (bob, bob_dev, _, bob_cam_sock) = bind_and_consume(&backend, room_id, alice.cam_pid, now)
        .await
        .unwrap();
    let (_, _, _, charlie_scr_sock) = bind_and_consume(&backend, room_id, alice.screen_pid, now)
        .await
        .unwrap();

    let screen_pkt = build_srtp_packet(1002, 1, 12, 0, 0, b"opaque-screen-1");
    alice
        .sock
        .send_to(&screen_pkt, alice.sfu_addr)
        .await
        .unwrap();
    assert_eq!(
        recv_udp_packet(&charlie_scr_sock).await.as_deref(),
        Some(screen_pkt.as_slice())
    );

    // Act: Bob BOLA -> Forbidden; Alice closes screen_share -> OK; repeat -> NotFound
    let bola = close_producer_cmd(&backend, room_id, bob, bob_dev, alice.screen_pid)
        .await
        .unwrap_err();
    let closed = close_producer_cmd(
        &backend,
        room_id,
        alice.user_id,
        alice.device_id,
        alice.screen_pid,
    )
    .await
    .unwrap();
    let repeat = close_producer_cmd(
        &backend,
        room_id,
        alice.user_id,
        alice.device_id,
        alice.screen_pid,
    )
    .await
    .unwrap_err();

    // Assert
    assert!(matches!(
        bola,
        SfuError::Forbidden {
            reason: "producer_ownership_mismatch"
        }
    ));
    assert!(matches!(repeat, SfuError::ProducerNotFound { .. }));
    assert_screen_closed_outcome(&closed, alice.screen_pid);
    verify_post_close_forwarding(&alice, &bob_cam_sock, &charlie_scr_sock)
        .await
        .unwrap();
    let rooms = backend.list_rooms().await.unwrap();
    assert_eq!(rooms[0].participant_count, 3);
    assert_eq!(rooms[0].active_producers, 1);
}

#[test]
fn region_media_directory_multi_region_failover_meets_30s_sla() {
    // Arrange
    let t0 = 1_750_000_000_i64;
    let dir = RegionMediaDirectory::new(RegionRoutingPolicy {
        local_region: "ap-southeast".to_owned(),
        max_sfu_cpu_pct: 70,
        failover_timeout_secs: 30,
        failure_threshold: 2,
    })
    .unwrap();
    dir.upsert_region(RegionEndpoint {
        region_code: "ap-southeast".to_owned(),
        display_name: "Singapore".to_owned(),
        sfu_signaling_endpoint: "wss://sfu-sg.example.com/v1/ws".to_owned(),
        turn_urls: vec!["turns:turn-sg.example.com:443?transport=tcp".to_owned()],
        priority_weight: 10,
        rtt_ms: 14,
        health_status: RegionHealthStatus::Healthy,
        cpu_core_pct: 32,
        active_rooms: 3,
        last_heartbeat_unix_secs: t0,
        consecutive_failures: 0,
    })
    .unwrap();
    dir.upsert_region(RegionEndpoint {
        region_code: "eu-west".to_owned(),
        display_name: "Frankfurt".to_owned(),
        sfu_signaling_endpoint: "wss://sfu-eu.example.com/v1/ws".to_owned(),
        turn_urls: vec!["turns:turn-eu.example.com:443?transport=tcp".to_owned()],
        priority_weight: 20,
        rtt_ms: 95,
        health_status: RegionHealthStatus::Healthy,
        cpu_core_pct: 24,
        active_rooms: 2,
        last_heartbeat_unix_secs: t0 + 20,
        consecutive_failures: 0,
    })
    .unwrap();

    // Act
    let failed = dir.evaluate_health_timeouts(t0 + 31);
    let pick = dir.select_region(Some("ap-southeast"), t0 + 31).unwrap();

    // Assert
    assert_eq!(failed, vec!["ap-southeast".to_owned()]);
    assert_eq!(pick.selected.region_code, "eu-west");
    assert!(pick.failover_applied);
}

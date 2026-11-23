//! Integration tests for zero-decryption SRTP forwarding, pause/resume, and independent BWE.

mod support;

use std::net::SocketAddr;

use serde_json::{Value, json};
use tokio::net::UdpSocket;
use uuid::Uuid;

use chat_sfu_node::backend::{
    SfuControlAction, SfuControlEnvelope, SfuEventKind, SfuMediaBackend, SfuRoomSpec,
    SfuRouterBackend,
};
use chat_sfu_node::svc::SvcLayerTier;

use support::{
    bind_and_consume, bind_loopback_udp, build_srtp_packet, create_and_connect_udp_transport,
    join_peer, make_backend, produce_video, recv_udp_packet, set_consumer_pause,
};

struct ThreePeerSetup {
    u_pub: Uuid,
    d_pub: Uuid,
    u_b: Uuid,
    d_b: Uuid,
    pub_sock: UdpSocket,
    a_sock: UdpSocket,
    b_sock: UdpSocket,
    sfu_pub_addr: SocketAddr,
    cons_b: Uuid,
}

async fn setup_three_peer_room(
    backend: &SfuRouterBackend,
    room_id: &str,
    now: i64,
    ssrc: u32,
) -> Result<ThreePeerSetup, Box<dyn std::error::Error>> {
    backend
        .allocate_room(SfuRoomSpec {
            room_id: room_id.to_owned(),
            conversation_id: Uuid::now_v7(),
            max_participants: 16,
            created_at_unix_secs: now,
        })
        .await?;
    let (u_pub, d_pub) = (Uuid::now_v7(), Uuid::now_v7());
    let join_events = join_peer(backend, room_id, u_pub, d_pub, now).await?;
    if join_events != vec![SfuEventKind::MediaReady, SfuEventKind::PeerJoined] {
        return Err("unexpected join events".into());
    }
    let pub_sock = bind_loopback_udp().await?;
    let (t_pub, sfu_pub_addr) =
        create_and_connect_udp_transport(backend, room_id, u_pub, d_pub, "send", None).await?;
    let (producer_id, prod_events) =
        produce_video(backend, room_id, u_pub, d_pub, t_pub, ssrc).await?;
    if prod_events != vec![SfuEventKind::NewProducer] {
        return Err("missing NewProducer event".into());
    }
    let (_, _, _, a_sock) = bind_and_consume(backend, room_id, producer_id, now).await?;
    let (u_b, d_b, cons_b, b_sock) = bind_and_consume(backend, room_id, producer_id, now).await?;
    Ok(ThreePeerSetup {
        u_pub,
        d_pub,
        u_b,
        d_b,
        pub_sock,
        a_sock,
        b_sock,
        sfu_pub_addr,
        cons_b,
    })
}

async fn setup_subscriber_with_bwe(
    backend: &SfuRouterBackend,
    room_id: &str,
    producer_id: Uuid,
    now: i64,
    downlink_kbps: u32,
) -> Result<(UdpSocket, SvcLayerTier), Box<dyn std::error::Error>> {
    let (uid, did, cid, rx_sock) = bind_and_consume(backend, room_id, producer_id, now).await?;
    let params = serde_json::to_vec(&json!({
        "consumer_id": cid,
        "estimated_downlink_kbps": downlink_kbps,
        "visibility": "visible",
        "is_active_speaker": true
    }))?;
    let set_out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id: uid,
            device_id: did,
            action: SfuControlAction::SetLayers,
            json_params: params,
        })
        .await?;
    let tier_str = serde_json::from_slice::<Value>(&set_out.json_result)?
        .get("tier")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let tier = match tier_str.as_str() {
        "LOW_180P" => SvcLayerTier::Low180p,
        "HIGH_720P" => SvcLayerTier::High720p,
        "MEDIUM_360P" => SvcLayerTier::Medium360p,
        _ => SvcLayerTier::AudioOnly,
    };
    Ok((rx_sock, tier))
}

async fn setup_eight_bwe_subscribers(
    backend: &SfuRouterBackend,
    room_id: &str,
    producer_id: Uuid,
    now: i64,
) -> Result<Vec<(usize, UdpSocket)>, Box<dyn std::error::Error>> {
    let mut subscribers = Vec::with_capacity(8);
    for idx in 0..8_usize {
        let kbps = if idx == 0 { 150 } else { 1_500 };
        let (sock, tier) =
            setup_subscriber_with_bwe(backend, room_id, producer_id, now, kbps).await?;
        let expected = if idx == 0 {
            SvcLayerTier::Low180p
        } else {
            SvcLayerTier::High720p
        };
        if tier != expected {
            return Err("unexpected subscriber tier".into());
        }
        subscribers.push((idx, sock));
    }
    Ok(subscribers)
}

async fn assert_leave_emits_producer_closed_and_peer_left(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
) -> Result<(), Box<dyn std::error::Error>> {
    let leave_out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::Leave,
            json_params: Vec::new(),
        })
        .await?;
    let leave_kinds: Vec<SfuEventKind> = leave_out.events.into_iter().map(|e| e.kind).collect();
    if !leave_kinds.contains(&SfuEventKind::ProducerClosed)
        || !leave_kinds.contains(&SfuEventKind::PeerLeft)
    {
        return Err("missing ProducerClosed or PeerLeft".into());
    }
    Ok(())
}

#[tokio::test]
async fn srtp_zero_decryption_forwarding_preserves_every_bit_and_honors_pause_resume() {
    // Arrange
    let now = 1_763_900_000_i64;
    let (backend, _clock) = make_backend(now, 2).expect("backend");
    let room_id = "room-srtp-zero";
    let ssrc = 0xDEAD_BEEF_u32;
    let s = setup_three_peer_room(&backend, room_id, now, ssrc)
        .await
        .expect("setup 3 peers");

    // Act & Assert: initial bit-exact forwarding and active speaker election
    let pkt_1 = build_srtp_packet(ssrc, 1, 14, 2, 2, &[0x99, 0x00, 0xFE, 0xED, 0x13, 0x37]);
    s.pub_sock
        .send_to(&pkt_1, s.sfu_pub_addr)
        .await
        .expect("send 1");
    assert_eq!(recv_udp_packet(&s.a_sock).await, Some(pkt_1.clone()));
    assert_eq!(recv_udp_packet(&s.b_sock).await, Some(pkt_1));

    let spk_evt = backend.elect_active_speakers(room_id).expect("speakers");
    assert_eq!(spk_evt.kind, SfuEventKind::ActiveSpeakers);
    assert_eq!(spk_evt.peer_user_id, s.u_pub);

    // Act & Assert: pause consumer B drops only B's packets
    set_consumer_pause(&backend, room_id, s.u_b, s.d_b, s.cons_b, true)
        .await
        .expect("pause");
    assert_eq!(
        backend.metrics_snapshot().expect("snap").paused_consumers,
        1
    );
    let pkt_2 = build_srtp_packet(ssrc, 2, 16, 2, 2, &[0xCA, 0xFE, 0xBA, 0xBE]);
    s.pub_sock
        .send_to(&pkt_2, s.sfu_pub_addr)
        .await
        .expect("send 2");
    assert_eq!(recv_udp_packet(&s.a_sock).await, Some(pkt_2));
    assert!(recv_udp_packet(&s.b_sock).await.is_none());

    // Act & Assert: resume consumer B restores forwarding and leave emits teardown events
    set_consumer_pause(&backend, room_id, s.u_b, s.d_b, s.cons_b, false)
        .await
        .expect("resume");
    let pkt_3 = build_srtp_packet(ssrc, 3, 12, 2, 2, &[0x55, 0x66, 0x77, 0x88]);
    s.pub_sock
        .send_to(&pkt_3, s.sfu_pub_addr)
        .await
        .expect("send 3");
    assert_eq!(recv_udp_packet(&s.a_sock).await, Some(pkt_3.clone()));
    assert_eq!(recv_udp_packet(&s.b_sock).await, Some(pkt_3));

    let counters = backend.forwarding_counters();
    assert_eq!(counters.forwarded_packets, 5);
    assert!(counters.dropped_packets >= 1);
    assert_leave_emits_producer_closed_and_peer_left(&backend, room_id, s.u_pub, s.d_pub)
        .await
        .expect("leave");
}

#[tokio::test]
async fn independent_bwe_downgrades_one_weak_peer_while_keeping_seven_at_high720p() {
    // Arrange
    let now = 1_763_900_000_i64;
    let (backend, _clock) = make_backend(now, 2).expect("backend");
    let room_id = "room-bwe-8";
    backend
        .allocate_room(SfuRoomSpec {
            room_id: room_id.to_owned(),
            conversation_id: Uuid::now_v7(),
            max_participants: 16,
            created_at_unix_secs: now,
        })
        .await
        .expect("alloc");

    let (u_pub, d_pub) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(&backend, room_id, u_pub, d_pub, now)
        .await
        .expect("join pub");
    let pub_sock = bind_loopback_udp().await.expect("bind pub");
    let (t_pub, sfu_pub_addr) =
        create_and_connect_udp_transport(&backend, room_id, u_pub, d_pub, "send", None)
            .await
            .expect("pub transport");
    let (producer_id, _) = produce_video(&backend, room_id, u_pub, d_pub, t_pub, 0x1234_5678)
        .await
        .expect("produce");
    backend.observe_audio_level(room_id, u_pub, 10, true);
    let subscribers = setup_eight_bwe_subscribers(&backend, room_id, producer_id, now)
        .await
        .expect("setup 8 subscribers");

    // Act & Assert: high spatial layer skips weak subscriber 0 while 7 peers receive it
    let high_pkt = build_srtp_packet(0x1234_5678, 10, 10, 2, 2, &[0x72, 0x09]);
    pub_sock
        .send_to(&high_pkt, sfu_pub_addr)
        .await
        .expect("send high");
    for (idx, sock) in &subscribers {
        let got = recv_udp_packet(sock).await;
        if *idx == 0 {
            assert!(got.is_none(), "weak subscriber must drop spatial=2");
        } else {
            assert_eq!(got.as_deref(), Some(high_pkt.as_slice()));
        }
    }

    // Act & Assert: base layer reaches all 8 subscribers
    let low_pkt = build_srtp_packet(0x1234_5678, 11, 10, 0, 1, &[0x18, 0x00]);
    pub_sock
        .send_to(&low_pkt, sfu_pub_addr)
        .await
        .expect("send low");
    for (_idx, sock) in &subscribers {
        assert_eq!(
            recv_udp_packet(sock).await.as_deref(),
            Some(low_pkt.as_slice())
        );
    }
}

//! Integration tests for `SfuRouterBackend` over real `:0` UDP sockets and `FixedClock` (`WP-23`).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use tokio::net::UdpSocket;
use tokio::time::timeout;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::ErrorCode;
use chat_common::security::{CallJoinTokenClaims, Ed25519JwtCodec};

use chat_sfu_node::backend::{
    SfuControlAction, SfuControlEnvelope, SfuError, SfuEventKind, SfuMediaBackend, SfuRoomSpec,
    SfuRouterBackend, SfuRouterOptions,
};
use chat_sfu_node::room::{DEFAULT_MAX_PARTICIPANTS_PER_ROOM, DEFAULT_MAX_ROOMS};
use chat_sfu_node::router::RFC8285_ONE_BYTE_PROFILE;
use chat_sfu_node::svc::SvcLayerTier;
use chat_sfu_node::token::SfuTokenVerifier;

const TEST_SEED: [u8; 32] = [0x7A_u8; 32];

fn make_backend(now: i64, worker_count: usize) -> Option<(SfuRouterBackend, Arc<FixedClock>)> {
    let codec = Ed25519JwtCodec::from_seed(TEST_SEED, "chat-gateway", "chat-sfu");
    let verifier = SfuTokenVerifier::from_ed25519_public_bytes(
        codec.public_key_bytes(),
        "chat-gateway",
        "chat-sfu",
    );
    let ts = DateTime::<Utc>::from_timestamp(now, 0)?;
    let clock = Arc::new(FixedClock::new(ts));
    let mut opts = SfuRouterOptions::ephemeral_for_tests();
    opts.worker_count = worker_count;
    let backend = SfuRouterBackend::with_options(opts, verifier, clock.clone()).ok()?;
    Some((backend, clock))
}

fn sign_join_token(room_id: &str, user_id: Uuid, device_id: Uuid, now: i64) -> Option<String> {
    let mut pkcs8 = [
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0,
    ];
    if let Some(slot) = pkcs8.get_mut(16..) {
        slot.copy_from_slice(&TEST_SEED);
    }
    let claims = CallJoinTokenClaims {
        room_id: room_id.to_owned(),
        sub: user_id,
        did: device_id,
        can_publish: true,
        can_screen_share: true,
        iat: now,
        exp: now + 300,
        iss: "chat-gateway".to_owned(),
        aud: "chat-sfu".to_owned(),
    };
    jsonwebtoken::encode(
        &Header::new(Algorithm::EdDSA),
        &claims,
        &EncodingKey::from_ed_der(&pkcs8),
    )
    .ok()
}

async fn join_peer(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    now: i64,
) -> Result<Vec<SfuEventKind>, SfuError> {
    let token = sign_join_token(room_id, user_id, device_id, now).ok_or(SfuError::Internal {
        message: "sign join token".to_owned(),
    })?;
    let json_params = serde_json::to_vec(&json!({ "call_join_token": token })).map_err(|err| {
        SfuError::Internal {
            message: err.to_string(),
        }
    })?;
    let out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::Join,
            json_params,
        })
        .await?;
    Ok(out.events.into_iter().map(|e| e.kind).collect())
}

async fn bind_loopback_udp() -> Result<UdpSocket, std::io::Error> {
    UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).await
}

fn parse_uuid_field(raw: &[u8], key: &str) -> Result<Uuid, SfuError> {
    let parsed: Value = serde_json::from_slice(raw).map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    let text = parsed
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| SfuError::Internal {
            message: format!("missing {key}"),
        })?;
    Uuid::parse_str(text).map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })
}

async fn create_and_connect_udp_transport(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    direction: &str,
    remote_addr: Option<SocketAddr>,
) -> Result<(Uuid, SocketAddr), SfuError> {
    let params = serde_json::to_vec(&json!({ "direction": direction })).map_err(|err| {
        SfuError::Internal {
            message: err.to_string(),
        }
    })?;
    let created = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::CreateTransport,
            json_params: params,
        })
        .await?;
    let val: Value =
        serde_json::from_slice(&created.json_result).map_err(|err| SfuError::Internal {
            message: err.to_string(),
        })?;
    let tid = parse_uuid_field(&created.json_result, "transport_id")?;
    let port_u64 = val
        .get("local_port")
        .and_then(Value::as_u64)
        .ok_or_else(|| SfuError::Internal {
            message: "missing local_port".to_owned(),
        })?;
    let port = u16::try_from(port_u64).map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    let ip: IpAddr = val
        .get("local_ip")
        .and_then(Value::as_str)
        .ok_or_else(|| SfuError::Internal {
            message: "missing local_ip".to_owned(),
        })?
        .parse()
        .map_err(|_| SfuError::Internal {
            message: "invalid ip".to_owned(),
        })?;
    let local_addr = SocketAddr::new(ip, port);

    let connect_json = match remote_addr {
        Some(addr) => json!({ "transport_id": tid, "remote_addr": addr.to_string() }),
        None => json!({ "transport_id": tid }),
    };
    let connect_params = serde_json::to_vec(&connect_json).map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::ConnectTransport,
            json_params: connect_params,
        })
        .await?;
    Ok((tid, local_addr))
}

async fn produce_video(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    transport_id: Uuid,
    ssrc: u32,
) -> Result<(Uuid, Vec<SfuEventKind>), SfuError> {
    let params = serde_json::to_vec(&json!({
        "transport_id": transport_id,
        "kind": "video",
        "ssrc": ssrc,
        "source_kind": "camera"
    }))
    .map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    let out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::Produce,
            json_params: params,
        })
        .await?;
    let pid = parse_uuid_field(&out.json_result, "producer_id")?;
    let kinds = out.events.into_iter().map(|e| e.kind).collect();
    Ok((pid, kinds))
}

async fn consume_stream(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    transport_id: Uuid,
    producer_id: Uuid,
) -> Result<Uuid, SfuError> {
    let params = serde_json::to_vec(&json!({
        "transport_id": transport_id,
        "producer_id": producer_id
    }))
    .map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    let out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::Consume,
            json_params: params,
        })
        .await?;
    parse_uuid_field(&out.json_result, "consumer_id")
}

fn build_srtp_packet(
    ssrc: u32,
    seq: u16,
    audio_dbov: u8,
    spatial: u8,
    temporal: u8,
    opaque_srtp_payload: &[u8],
) -> Vec<u8> {
    let mut pkt = Vec::new();
    pkt.push(0x91);
    pkt.push(0xE0);
    pkt.extend_from_slice(&seq.to_be_bytes());
    pkt.extend_from_slice(&48_000_u32.to_be_bytes());
    pkt.extend_from_slice(&ssrc.to_be_bytes());
    pkt.extend_from_slice(&0x1020_3040_u32.to_be_bytes());

    pkt.extend_from_slice(&RFC8285_ONE_BYTE_PROFILE.to_be_bytes());
    pkt.extend_from_slice(&2_u16.to_be_bytes());
    pkt.extend_from_slice(&[
        0x10,
        0x80 | (audio_dbov & 0x7F),
        0x22,
        0xE0 | (temporal & 0x07),
        spatial & 0x07,
        0x11,
        0x00,
        0x00,
    ]);
    pkt.extend_from_slice(opaque_srtp_payload);
    pkt
}

async fn recv_udp_packet(sock: &UdpSocket) -> Option<Vec<u8>> {
    let mut buf = [0_u8; 2_048];
    match timeout(Duration::from_millis(250), sock.recv_from(&mut buf)).await {
        Ok(Ok((len, _))) => buf.get(..len).map(<[u8]>::to_vec),
        _ => None,
    }
}

async fn set_consumer_pause(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    consumer_id: Uuid,
    pause: bool,
) -> Result<(), SfuError> {
    let action = if pause {
        SfuControlAction::PauseConsumer
    } else {
        SfuControlAction::ResumeConsumer
    };
    let json_params =
        serde_json::to_vec(&json!({ "consumer_id": consumer_id })).map_err(|err| {
            SfuError::Internal {
                message: err.to_string(),
            }
        })?;
    backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action,
            json_params,
        })
        .await?;
    Ok(())
}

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

async fn bind_and_consume(
    backend: &SfuRouterBackend,
    room_id: &str,
    producer_id: Uuid,
    now: i64,
) -> Result<(Uuid, Uuid, Uuid, UdpSocket), Box<dyn std::error::Error>> {
    let (uid, did) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(backend, room_id, uid, did, now).await?;
    let sock = bind_loopback_udp().await?;
    let (tid, _) = create_and_connect_udp_transport(
        backend,
        room_id,
        uid,
        did,
        "recv",
        Some(sock.local_addr()?),
    )
    .await?;
    let cid = consume_stream(backend, room_id, uid, did, tid, producer_id).await?;
    Ok((uid, did, cid, sock))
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
    let now = 1_763_900_000_i64;
    let (backend, _clock) = make_backend(now, 2).expect("backend");
    let room_id = "room-srtp-zero";
    let ssrc = 0xDEAD_BEEF_u32;
    let s = setup_three_peer_room(&backend, room_id, now, ssrc)
        .await
        .expect("setup 3 peers");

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
async fn room_capacity_enforces_16_peers_and_10_rooms_returning_room_capacity_reached() {
    let now = 1_763_900_000_i64;
    let (backend, _clock) = make_backend(now, 2).expect("backend");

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
async fn independent_bwe_downgrades_one_weak_peer_while_keeping_seven_at_high720p() {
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

#[tokio::test]
async fn kick_participant_tears_down_media_under_3s_and_blocks_reconnect() {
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
    let _ = produce_video(&backend, room_id, u_kick, d_kick, t_kick, 0x5555_0001)
        .await
        .expect("produce kick");

    let start = Instant::now();
    let events = backend
        .kick_participant(room_id, u_kick)
        .await
        .expect("kick");
    assert!(start.elapsed() < Duration::from_secs(3));

    let kinds: Vec<SfuEventKind> = events.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&SfuEventKind::ProducerClosed));
    assert!(kinds.contains(&SfuEventKind::PeerKicked));

    let reconnect_err = join_peer(&backend, room_id, u_kick, d_kick, now + 5)
        .await
        .expect_err("kicked peer must be blocked from reconnecting");
    assert!(matches!(
        reconnect_err,
        SfuError::PeerKicked { user_id, .. } if user_id == u_kick
    ));
    assert_eq!(reconnect_err.error_code(), ErrorCode::Forbidden);
}

#[tokio::test]
async fn empty_room_reaper_closes_single_peer_room_after_60s_with_fixed_clock() {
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

    assert!(
        backend
            .reap_empty_rooms(now + 69, 60)
            .await
            .expect("reap 59s")
            .is_empty()
    );
    let reaped = backend
        .reap_empty_rooms(now + 70, 60)
        .await
        .expect("reap 60s");
    assert_eq!(reaped, vec![room_id.to_owned()]);
    assert!(backend.list_rooms().await.expect("list").is_empty());
}

#[tokio::test]
async fn worker_restart_recovers_within_5s_and_emits_bounded_reconnect_media() {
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

    let start = Instant::now();
    let notices = backend.restart_worker(0).await.expect("restart worker 0");
    assert!(start.elapsed() <= Duration::from_secs(5));
    assert_eq!(notices.len(), 2);
    for notice in &notices {
        assert!(notice.jitter_ms <= 2_500);
        assert_eq!(notice.reason, "SFU_WORKER_RESTART");
    }

    let health = backend.health_check().await.expect("health");
    assert!(health.healthy);
    assert_eq!(health.active_workers, 2);
    assert_eq!(health.active_rooms, 4);
}

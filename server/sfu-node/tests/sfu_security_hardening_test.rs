//! Security hardening integration tests for `chat-sfu-node` (`SEC-G3-H01`, `SEC-G3-H02`,
//! `SEC-G3-M01`, `SEC-G3-L01`, `SEC-G3-L02`).

mod support;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde_json::json;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::security::Ed25519JwtCodec;
use chat_sfu_node::backend::{
    SfuControlAction, SfuControlEnvelope, SfuError, SfuEventKind, SfuMediaBackend, SfuRoomSpec,
    SfuRouterBackend, SfuRouterOptions,
};
use chat_sfu_node::room::{
    MAX_PRODUCERS_PER_PEER, MAX_TRANSPORTS_PER_PEER, validate_remote_udp_addr,
};
use chat_sfu_node::token::SfuTokenVerifier;

use support::{
    TEST_SEED, bind_and_consume, bind_loopback_udp, build_srtp_packet, consume_stream,
    create_and_connect_udp_transport, join_peer, make_backend, produce_video, recv_udp_packet,
    sign_join_token,
};

fn make_non_loopback_backend(now: i64) -> Option<SfuRouterBackend> {
    let codec = Ed25519JwtCodec::from_seed(TEST_SEED, "chat-gateway", "chat-sfu");
    let verifier = SfuTokenVerifier::from_ed25519_public_bytes(
        codec.public_key_bytes(),
        "chat-gateway",
        "chat-sfu",
    );
    let ts = DateTime::<Utc>::from_timestamp(now, 0)?;
    let clock = Arc::new(FixedClock::new(ts));
    let mut opts = SfuRouterOptions::ephemeral_for_tests();
    opts.bind_ip = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
    SfuRouterBackend::with_options(opts, verifier, clock).ok()
}

async fn alloc_room(
    backend: &SfuRouterBackend,
    room_id: &str,
    conv_id: Uuid,
    now: i64,
) -> Result<Uuid, SfuError> {
    let summary = backend
        .allocate_room(SfuRoomSpec {
            room_id: room_id.to_owned(),
            conversation_id: conv_id,
            max_participants: 16,
            created_at_unix_secs: now,
        })
        .await?;
    Ok(summary.conversation_id)
}

#[tokio::test]
async fn sec_g3_h01_post_reap_revocation_blocks_token_replay_across_reallocation() {
    let now = 1_763_900_000_i64;
    let (backend, clock) = make_backend(now, 2).expect("backend");
    let conv_id = Uuid::now_v7();
    let room_id = format!("sfu-{conv_id}-reap");
    assert_eq!(
        alloc_room(&backend, &room_id, conv_id, now)
            .await
            .expect("alloc"),
        conv_id
    );

    let (alice, alice_dev) = (Uuid::now_v7(), Uuid::now_v7());
    let (bob, bob_dev) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(&backend, &room_id, alice, alice_dev, now)
        .await
        .expect("alice join");
    let bob_tok = sign_join_token(&room_id, bob, bob_dev, now).expect("bob tok");
    let bob_join_params = serde_json::to_vec(&json!({ "call_join_token": bob_tok })).expect("json");
    let join_cmd = |params: Vec<u8>| SfuControlEnvelope {
        room_id: room_id.clone(),
        user_id: bob,
        device_id: bob_dev,
        action: SfuControlAction::Join,
        json_params: params,
    };
    backend
        .handle_control(join_cmd(bob_join_params.clone()))
        .await
        .expect("bob join");

    clock.advance_secs(10);
    backend
        .kick_participant(&room_id, bob)
        .await
        .expect("kick bob");
    clock.advance_secs(61);
    let reaped = backend.reap_empty_rooms(now + 71, 60).await.expect("reap");
    assert_eq!(reaped, vec![room_id.clone()]);
    assert!(backend.is_member_revoked(conv_id, bob, now + 75));

    assert_eq!(
        alloc_room(&backend, &room_id, conv_id, now + 75)
            .await
            .expect("realloc"),
        conv_id
    );
    let replay_err = backend
        .handle_control(join_cmd(bob_join_params))
        .await
        .unwrap_err();
    assert!(matches!(replay_err, SfuError::PeerKicked { user_id, .. } if user_id == bob));
}

#[tokio::test]
async fn sec_g3_h02_connect_transport_blocks_ssrf_remote_addrs() {
    let always_blocked = [
        "127.0.0.1:0",
        "198.51.100.10:0",
        "0.0.0.0:5000",
        "0.10.20.30:5000",
        "[::]:5000",
        "255.255.255.255:5000",
        "224.0.0.1:5000",
        "[ff02::1]:5000",
        "169.254.169.254:5000",
        "[fe80::1]:5000",
        "[::ffff:169.254.169.254]:5000",
    ];
    for raw in always_blocked {
        let addr: SocketAddr = raw.parse().expect("addr");
        assert!(validate_remote_udp_addr(addr, true).is_err(), "{raw}");
        assert!(validate_remote_udp_addr(addr, false).is_err(), "{raw}");
    }
    let non_loopback_blocked = [
        "127.0.0.1:5000",
        "[::1]:5000",
        "[::ffff:127.0.0.1]:5000",
        "10.0.0.1:5000",
        "172.16.0.1:5000",
        "192.168.1.1:5000",
        "100.64.0.1:5000",
        "[fd00::1]:5000",
        "[fc00::1]:5000",
    ];
    for raw in non_loopback_blocked {
        let addr: SocketAddr = raw.parse().expect("addr");
        assert!(validate_remote_udp_addr(addr, false).is_err(), "{raw}");
    }
    let pub_v4: SocketAddr = "198.51.100.10:50000".parse().expect("v4");
    let pub_v6: SocketAddr = "[2001:db8::1]:50000".parse().expect("v6");
    assert!(validate_remote_udp_addr(pub_v4, false).is_ok());
    assert!(validate_remote_udp_addr(pub_v6, false).is_ok());

    let now = 1_763_900_000_i64;
    let prod_backend = make_non_loopback_backend(now).expect("non-loopback backend");
    let room_id = "room-ssrf-check";
    alloc_room(&prod_backend, room_id, Uuid::now_v7(), now)
        .await
        .expect("alloc");
    let (u1, d1) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(&prod_backend, room_id, u1, d1, now)
        .await
        .expect("join");
    let loop_target: SocketAddr = "127.0.0.1:9999".parse().expect("loop");
    let err =
        create_and_connect_udp_transport(&prod_backend, room_id, u1, d1, "recv", Some(loop_target))
            .await
            .unwrap_err();
    assert!(matches!(err, SfuError::InvalidInput { .. }));
}

#[tokio::test]
async fn sec_g3_h02_enforces_per_peer_transport_producer_and_duplicate_consumer_quotas() {
    let now = 1_763_900_000_i64;
    let (backend, _) = make_backend(now, 2).expect("loopback backend");
    let room_id = "room-quota";
    alloc_room(&backend, room_id, Uuid::now_v7(), now)
        .await
        .expect("alloc");
    let (u1, d1) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(&backend, room_id, u1, d1, now)
        .await
        .expect("join u1");

    let mut t_first = Uuid::nil();
    for idx in 0..MAX_TRANSPORTS_PER_PEER {
        let (tid, _) = create_and_connect_udp_transport(&backend, room_id, u1, d1, "send", None)
            .await
            .expect("within transport quota");
        if idx == 0 {
            t_first = tid;
        }
    }
    let over_tr = create_and_connect_udp_transport(&backend, room_id, u1, d1, "send", None)
        .await
        .unwrap_err();
    assert!(matches!(over_tr, SfuError::InvalidInput { .. }));

    let mut p_first = Uuid::nil();
    for idx in 0..MAX_PRODUCERS_PER_PEER {
        let ssrc = 700_000 + u32::try_from(idx).expect("u32");
        let (pid, _) = produce_video(&backend, room_id, u1, d1, t_first, ssrc)
            .await
            .expect("within producer quota");
        if idx == 0 {
            p_first = pid;
        }
    }
    let over_prod = produce_video(&backend, room_id, u1, d1, t_first, 799_999)
        .await
        .unwrap_err();
    assert!(matches!(over_prod, SfuError::InvalidInput { .. }));

    let (u2, d2) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(&backend, room_id, u2, d2, now)
        .await
        .expect("join u2");
    let (t2, _) = create_and_connect_udp_transport(&backend, room_id, u2, d2, "recv", None)
        .await
        .expect("t2");
    consume_stream(&backend, room_id, u2, d2, t2, p_first)
        .await
        .expect("first consume");
    let dup = consume_stream(&backend, room_id, u2, d2, t2, p_first)
        .await
        .unwrap_err();
    assert!(matches!(dup, SfuError::InvalidInput { .. }));
}

async fn produce_auto_ssrc(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    transport_id: Uuid,
) -> Result<(Uuid, u32), Box<dyn std::error::Error>> {
    let json_params = serde_json::to_vec(&json!({
        "transport_id": transport_id,
        "kind": "video",
        "source_kind": "camera"
    }))?;
    let out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::Produce,
            json_params,
        })
        .await?;
    let val: serde_json::Value = serde_json::from_slice(&out.json_result)?;
    let ssrc_u64 = val
        .get("ssrc")
        .and_then(serde_json::Value::as_u64)
        .ok_or("missing ssrc")?;
    let ssrc = u32::try_from(ssrc_u64)?;
    let pid_str = val
        .get("producer_id")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing producer_id")?;
    let pid = Uuid::parse_str(pid_str)?;
    Ok((pid, ssrc))
}

#[tokio::test]
async fn sec_g3_l01_and_m01_verify_udp_src_filter_random_ssrc_and_device_eviction() {
    let now = 1_763_900_000_i64;
    let (backend, _) = make_backend(now, 2).expect("backend");
    let room_id = "room-src-evict";
    alloc_room(&backend, room_id, Uuid::now_v7(), now)
        .await
        .expect("alloc");

    let (u_pub, d_pub) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(&backend, room_id, u_pub, d_pub, now)
        .await
        .expect("join pub");
    let pub_sock = bind_loopback_udp().await.expect("pub sock");
    let rogue_sock = bind_loopback_udp().await.expect("rogue sock");
    let pub_local = pub_sock.local_addr().expect("pub local");
    let (t_pub, sfu_pub_addr) =
        create_and_connect_udp_transport(&backend, room_id, u_pub, d_pub, "send", Some(pub_local))
            .await
            .expect("pub transport");
    let (pid, ssrc) = produce_auto_ssrc(&backend, room_id, u_pub, d_pub, t_pub)
        .await
        .expect("produce auto ssrc");
    assert_ne!(ssrc, 100_001, "SSRC seed must be randomized");
    let (_, _, _, sub_sock) = bind_and_consume(&backend, room_id, pid, now)
        .await
        .expect("sub");

    let spoofed = build_srtp_packet(ssrc, 1, 10, 2, 2, b"SPOOF");
    rogue_sock
        .send_to(&spoofed, sfu_pub_addr)
        .await
        .expect("rogue");
    assert!(recv_udp_packet(&sub_sock).await.is_none());

    let legit = build_srtp_packet(ssrc, 2, 10, 2, 2, b"LEGIT");
    pub_sock.send_to(&legit, sfu_pub_addr).await.expect("legit");
    assert_eq!(recv_udp_packet(&sub_sock).await, Some(legit));

    let evict_events = backend
        .evict_device_session(u_pub, d_pub)
        .await
        .expect("evict");
    assert!(
        evict_events
            .iter()
            .any(|e| e.kind == SfuEventKind::ProducerClosed)
    );
    assert!(
        evict_events
            .iter()
            .any(|e| e.kind == SfuEventKind::PeerLeft && e.peer_user_id == u_pub)
    );

    let after_evict = build_srtp_packet(ssrc, 3, 10, 2, 2, b"AFTER_EVICT");
    pub_sock
        .send_to(&after_evict, sfu_pub_addr)
        .await
        .expect("after");
    assert!(recv_udp_packet(&sub_sock).await.is_none());

    assert!(matches!(
        join_peer(&backend, room_id, u_pub, d_pub, now).await,
        Err(SfuError::Unauthorized { .. })
    ));
    join_peer(&backend, room_id, u_pub, Uuid::now_v7(), now)
        .await
        .expect("new device can join");
}

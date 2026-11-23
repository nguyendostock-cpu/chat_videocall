use std::sync::Arc;

use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::security::{CallJoinTokenClaims, Ed25519JwtCodec};

use crate::backend::{SfuError, SfuEventKind, SfuRoomSpec};
use crate::token::SfuTokenVerifier;

use super::{
    DEFAULT_MAX_PARTICIPANTS_PER_ROOM, DEFAULT_MAX_ROOMS, DEFAULT_RECONNECT_MAX_JITTER_MS,
    RECONNECT_REASON_WORKER_RESTART, RoomCapacityPolicy, SfuRoomRegistry, WorkerPool,
};

fn sign_token(seed: [u8; 32], room_id: &str, user_id: Uuid, device_id: Uuid, now: i64) -> String {
    let mut pkcs8 = [
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0,
    ];
    pkcs8[16..].copy_from_slice(&seed);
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
    .expect("encode test token")
}

fn build_registry(now: i64) -> (SfuRoomRegistry, Arc<FixedClock>, [u8; 32]) {
    let seed = [0x55_u8; 32];
    let codec = Ed25519JwtCodec::from_seed(seed, "chat-gateway", "chat-sfu");
    let verifier = SfuTokenVerifier::from_ed25519_public_bytes(
        codec.public_key_bytes(),
        "chat-gateway",
        "chat-sfu",
    );
    let clock = Arc::new(FixedClock::new(
        DateTime::<Utc>::from_timestamp(now, 0).expect("valid ts"),
    ));
    let reg = SfuRoomRegistry::new(RoomCapacityPolicy::default(), 2, verifier, clock.clone())
        .expect("registry");
    (reg, clock, seed)
}

#[test]
fn registry_enforces_max_10_rooms_and_max_16_participants() {
    let now = 1_763_900_000_i64;
    let (mut reg, _clock, seed) = build_registry(now);

    for i in 0..DEFAULT_MAX_ROOMS {
        let room_id = format!("room-{i}");
        reg.allocate_room(SfuRoomSpec {
            room_id,
            conversation_id: Uuid::now_v7(),
            max_participants: DEFAULT_MAX_PARTICIPANTS_PER_ROOM,
            created_at_unix_secs: now,
        })
        .expect("allocate room within cap");
    }
    let over_rooms = reg.allocate_room(SfuRoomSpec {
        room_id: "room-overflow".to_owned(),
        conversation_id: Uuid::now_v7(),
        max_participants: 16,
        created_at_unix_secs: now,
    });
    assert!(matches!(
        over_rooms,
        Err(SfuError::MaxRoomsReached { max_rooms: 10 })
    ));

    for _ in 0..16 {
        let uid = Uuid::now_v7();
        let did = Uuid::now_v7();
        let tok = sign_token(seed, "room-0", uid, did, now);
        let params = serde_json::to_vec(&serde_json::json!({ "call_join_token": tok })).unwrap();
        reg.join_peer("room-0", uid, did, &params)
            .expect("peer within 16 cap");
    }

    let u17 = Uuid::now_v7();
    let d17 = Uuid::now_v7();
    let tok17 = sign_token(seed, "room-0", u17, d17, now);
    let params17 = serde_json::to_vec(&serde_json::json!({ "call_join_token": tok17 })).unwrap();
    let err17 = reg.join_peer("room-0", u17, d17, &params17);
    assert!(matches!(
        err17,
        Err(SfuError::RoomCapacityReached {
            max_participants: 16,
            ..
        })
    ));
}

#[test]
fn registry_kick_blocks_reconnect_and_reaper_closes_single_peer_room_after_60s() {
    let now = 1_763_900_000_i64;
    let (mut reg, clock, seed) = build_registry(now);
    reg.allocate_room(SfuRoomSpec {
        room_id: "room-life".to_owned(),
        conversation_id: Uuid::now_v7(),
        max_participants: 16,
        created_at_unix_secs: now,
    })
    .expect("allocate room");

    let u1 = Uuid::now_v7();
    let d1 = Uuid::now_v7();
    let t1 = sign_token(seed, "room-life", u1, d1, now);
    let p1 = serde_json::to_vec(&serde_json::json!({ "call_join_token": t1 })).unwrap();
    reg.join_peer("room-life", u1, d1, &p1).expect("join u1");

    let u2 = Uuid::now_v7();
    let d2 = Uuid::now_v7();
    let t2 = sign_token(seed, "room-life", u2, d2, now);
    let p2 = serde_json::to_vec(&serde_json::json!({ "call_join_token": t2 })).unwrap();
    reg.join_peer("room-life", u2, d2, &p2).expect("join u2");

    // Kick u2 at t = now + 10 -> drops back to 1 peer -> EmptySince(now + 10)
    clock.advance_secs(10);
    let (_drop_routes, kick_events) = reg.kick_participant("room-life", u2).expect("kick u2");
    assert!(
        kick_events
            .iter()
            .any(|e| e.kind == SfuEventKind::PeerKicked && e.peer_user_id == u2)
    );
    assert!(matches!(
        reg.join_peer("room-life", u2, d2, &p2),
        Err(SfuError::PeerKicked { user_id, .. }) if user_id == u2
    ));

    // At t = now + 69 (59s empty): not reaped; at t = now + 70 (60s empty): reaped!
    assert!(reg.reap_empty_rooms(now + 69, 60).is_empty());
    let reaped = reg.reap_empty_rooms(now + 70, 60);
    assert_eq!(reaped, vec!["room-life".to_owned()]);
    assert!(reg.list_rooms().is_empty());
}

#[test]
fn worker_pool_assigns_least_loaded_and_restart_bounds_jitter_within_2500ms() {
    assert!(WorkerPool::new(0).is_err());
    assert!(WorkerPool::new(5).is_err());

    let mut pool = WorkerPool::new(2).expect("valid 2 workers");
    assert_eq!(pool.assign_least_loaded().expect("w0"), 0);
    assert_eq!(pool.assign_least_loaded().expect("w1"), 1);
    pool.mark_restarting(0).expect("mark 0");
    assert_eq!(pool.healthy_workers(), 1);
    pool.complete_restart(0).expect("complete 0");
    assert_eq!(pool.healthy_workers(), 2);
    assert_eq!(pool.slot(0).expect("slot 0").restart_count, 1);

    let notices = WorkerPool::build_reconnect_notices(
        &["room-a".to_owned(), "room-b".to_owned()],
        DEFAULT_RECONNECT_MAX_JITTER_MS,
    );
    assert_eq!(notices.len(), 2);
    for notice in notices {
        assert!(notice.jitter_ms <= DEFAULT_RECONNECT_MAX_JITTER_MS);
        assert_eq!(notice.reason, RECONNECT_REASON_WORKER_RESTART);
    }
}

#[test]
fn registry_enforces_max_64_consumers_per_peer_and_control_json_cap() {
    use super::control::{MAX_SFU_CONTROL_JSON_BYTES, parse_json_or_default, parse_json_required};
    use super::types::{ProducerRecord, ensure_peer_consumer_quota};
    use super::{MAX_CONSUMERS_PER_PEER, MediaKindParam};
    use crate::svc::SfuTrackSourceKind;

    let now = 1_763_900_000_i64;
    let (mut reg, _, seed) = build_registry(now);
    reg.allocate_room(SfuRoomSpec {
        room_id: "room-c64".to_owned(),
        conversation_id: Uuid::now_v7(),
        max_participants: 16,
        created_at_unix_secs: now,
    })
    .expect("alloc");
    let (uid, did, tid) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let tok = sign_token(seed, "room-c64", uid, did, now);
    let jp = serde_json::to_vec(&serde_json::json!({ "call_join_token": tok })).unwrap();
    reg.join_peer("room-c64", uid, did, &jp).expect("join");
    let local = "127.0.0.1:45000".parse().unwrap();
    reg.commit_transport(
        "room-c64",
        uid,
        tid,
        crate::router::TransportDirection::Recv,
        local,
    )
    .expect("tr");

    let mut pids = Vec::with_capacity(MAX_CONSUMERS_PER_PEER + 1);
    for i in 0..=MAX_CONSUMERS_PER_PEER {
        let pid = Uuid::now_v7();
        let rec = ProducerRecord {
            producer_id: pid,
            user_id: Uuid::now_v7(),
            ssrc: 1000 + u32::try_from(i).unwrap(),
            kind: MediaKindParam::Video,
            source_kind: SfuTrackSourceKind::Camera,
        };
        reg.rooms
            .get_mut("room-c64")
            .unwrap()
            .producers
            .insert(pid, rec);
        pids.push(pid);
    }
    for &pid in &pids[..MAX_CONSUMERS_PER_PEER] {
        let params = super::ConsumeParams {
            transport_id: tid,
            producer_id: pid,
            paused: false,
            spatial: None,
            temporal: None,
        };
        reg.register_consumer("room-c64", uid, params)
            .expect("within 64 cap");
    }
    let room = reg.rooms.get("room-c64").expect("room");
    assert!(ensure_peer_consumer_quota(room, uid, pids[MAX_CONSUMERS_PER_PEER]).is_err());

    let oversized = vec![b' '; MAX_SFU_CONTROL_JSON_BYTES + 1];
    assert!(parse_json_required::<serde_json::Value>(&oversized, "TEST").is_err());
    assert!(parse_json_or_default::<super::CreateTransportParams>(&oversized, "TEST").is_err());
}

fn join_params_bytes(seed: [u8; 32], room_id: &str, uid: Uuid, did: Uuid, now: i64) -> Vec<u8> {
    let tok = sign_token(seed, room_id, uid, did, now);
    serde_json::to_vec(&serde_json::json!({ "call_join_token": tok })).unwrap()
}

#[test]
fn producer_closed_events_include_kind_and_source_kind_and_disconnect_allows_rejoin() {
    use super::{MediaKindParam, ProduceParams};
    use crate::router::TransportDirection;
    use crate::svc::SfuTrackSourceKind;

    let now = 1_763_900_500_i64;
    let (mut reg, _, seed) = build_registry(now);
    let spec = SfuRoomSpec {
        room_id: "room-pc".to_owned(),
        conversation_id: Uuid::now_v7(),
        max_participants: 16,
        created_at_unix_secs: now,
    };
    reg.allocate_room(spec).expect("alloc");
    assert_eq!(reg.active_room_count(), 1);

    let ((u1, d1), (u2, d2)) = (
        (Uuid::now_v7(), Uuid::now_v7()),
        (Uuid::now_v7(), Uuid::now_v7()),
    );
    let (p1, p2) = (
        join_params_bytes(seed, "room-pc", u1, d1, now),
        join_params_bytes(seed, "room-pc", u2, d2, now),
    );
    reg.join_peer("room-pc", u1, d1, &p1).expect("u1 join");
    reg.join_peer("room-pc", u2, d2, &p2).expect("u2 join");

    let (tid, local) = (Uuid::now_v7(), "127.0.0.1:45100".parse().unwrap());
    reg.commit_transport("room-pc", u2, tid, TransportDirection::Send, local)
        .expect("transport");
    let produce = ProduceParams {
        transport_id: tid,
        kind: MediaKindParam::Video,
        ssrc: Some(0xDEAD_BEEF),
        source_kind: SfuTrackSourceKind::ScreenShare,
    };
    let (prod_id, _, _) = reg
        .register_producer("room-pc", u2, produce)
        .expect("produce");

    let (drops, events) = reg
        .disconnect_device_session(u2, d2)
        .expect("disconnect u2");
    assert_eq!(drops.len(), 1);
    let closed_ev = events
        .iter()
        .find(|e| e.kind == SfuEventKind::ProducerClosed)
        .unwrap();
    let closed_json: serde_json::Value = serde_json::from_slice(&closed_ev.json_payload).unwrap();
    assert_eq!(closed_json["producer_id"], prod_id.to_string());
    assert_eq!(closed_json["kind"], "video");
    assert_eq!(closed_json["source_kind"], "screen_share");
    let left_ev = events
        .iter()
        .find(|e| e.kind == SfuEventKind::PeerLeft)
        .unwrap();
    let left_json: serde_json::Value = serde_json::from_slice(&left_ev.json_payload).unwrap();
    assert_eq!(left_json["reason"], "WS_DISCONNECTED");

    reg.join_peer("room-pc", u2, d2, &p2)
        .expect("u2 rejoins after transient WS drop");
    reg.close_room("room-pc").expect("close room");
    assert_eq!(reg.active_room_count(), 0);
}

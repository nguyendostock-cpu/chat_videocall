//! Direct SFU group call capacity, producer/speaker tracking, reconnect media, and kick tests.

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::sfu::{
    MAX_SFU_PARTICIPANTS, RECONNECT_MEDIA_DEADLINE_MS, SfuControlActionKind, SfuEndReason,
    SfuMediaTrackKind, SfuSessionEffect, SfuSessionManager, SfuSessionPhase,
};
use crate::transport::CoreErrorCode;

use super::fixtures::{sample_group_input, sfu_event};

#[test]
fn group_call_enforces_token_ttl_and_max_16_participants() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let bad_ttl = sample_group_input("room-g", 3, 301);
    let too_many = sample_group_input("room-g", 17, 300);

    // Act & Assert 1: reject >300s TTL and 17th participant on join
    assert_eq!(
        mgr.join_group_call(bad_ttl, 1_000)
            .expect_err("ttl > 300s")
            .code(),
        CoreErrorCode::InvalidInput
    );
    assert_eq!(
        mgr.join_group_call(too_many, 1_000)
            .expect_err("17th peer")
            .code(),
        CoreErrorCode::RoomCapacityReached
    );

    // Act 2: 16 participants join and 17th PEER_JOINED is rejected
    let _ = mgr
        .join_group_call(
            sample_group_input("room-g", MAX_SFU_PARTICIPANTS, 300),
            1_000,
        )
        .expect("join 16");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 1_400)
        .expect("ready");
    let cap_evt = mgr
        .on_sfu_event(&sfu_event("room-g", "PEER_JOINED", "u-17", b""), 1_500)
        .expect_err("17th join event");

    // Assert 2
    assert_eq!(mgr.participants().len(), 16);
    assert_eq!(cap_evt.code(), CoreErrorCode::RoomCapacityReached);
}

#[test]
fn group_call_tracks_producers_and_top4_active_speakers() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let _ = mgr
        .join_group_call(sample_group_input("room-g", 5, 300), 1_000)
        .expect("join");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 1_200)
        .expect("ready");

    // Act
    let _ = mgr
        .on_sfu_event(
            &sfu_event(
                "room-g",
                "NEW_PRODUCER",
                "u-2",
                br#"{"producer_id":"prod-scr-2","kind":"screen_share"}"#,
            ),
            1_300,
        )
        .expect("producer");
    let _ = mgr
        .on_sfu_event(
            &sfu_event(
                "room-g",
                "ACTIVE_SPEAKERS",
                "",
                br#"{"speaker_ids":["u-2","u-3","u-4","u-5","u-6"]}"#,
            ),
            1_400,
        )
        .expect("speakers");

    // Assert
    assert_eq!(mgr.remote_producers().len(), 1);
    assert_eq!(
        mgr.remote_producers()[0].kind,
        SfuMediaTrackKind::ScreenShare
    );
    assert_eq!(mgr.active_speakers(), &["u-2", "u-3", "u-4", "u-5"]);
}

#[test]
fn group_call_reconnect_media_renegotiates_without_closing_room() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let _ = mgr
        .join_group_call(sample_group_input("room-g", 4, 300), 1_000)
        .expect("join");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 1_200)
        .expect("ready");

    // Act
    let _ = mgr
        .on_reconnect_media(
            &proto::ReconnectMedia {
                room_id: "room-g".to_owned(),
                jitter_ms: 400,
                reason: "SFU_WORKER_RESTART".to_owned(),
            },
            10_000,
        )
        .expect("reconnect media");
    assert!(mgr.is_room_open());
    assert!(mgr.tick(10_399).is_empty());
    let rec_eff = mgr.tick(10_400);
    let rec_done = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 12_000)
        .expect("reconnected");

    // Assert
    assert_eq!(mgr.phase(), SfuSessionPhase::Active);
    assert!(rec_eff.iter().any(|e| matches!(
        e,
        SfuSessionEffect::SendWireSignal(p)
            if matches!(p.body, Some(wire_payload::Body::SfuControlRequest(ref r)) if r.action == "JOIN")
    )));
    assert!(rec_done.iter().any(|e| matches!(
        e,
        SfuSessionEffect::MediaReconnected {
            elapsed_ms: 2_000,
            ..
        }
    )));
}

#[test]
fn group_call_enforces_token_expiry_peer_kicked_and_reconnect_timeout() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let _ = mgr
        .join_group_call(sample_group_input("room-g", 3, 300), 1_000)
        .expect("join");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-g", "MEDIA_READY", "", b""), 1_100)
        .expect("ready");

    // Act: token expiry at 301_000 ms and PEER_KICKED
    assert!(!mgr.is_token_expired(300_999));
    assert!(mgr.is_token_expired(301_000));
    assert_eq!(
        mgr.build_control_request(SfuControlActionKind::Join, b"{}".to_vec(), 301_000)
            .expect_err("expired token")
            .code(),
        CoreErrorCode::Unauthenticated
    );
    let kick_eff = mgr
        .on_sfu_event(&sfu_event("room-g", "PEER_KICKED", "u-1", b""), 302_000)
        .expect("kicked");

    // Assert
    assert_eq!(mgr.phase(), SfuSessionPhase::Ended);
    assert!(mgr.is_kicked());
    assert!(kick_eff.iter().any(|e| matches!(
        e,
        SfuSessionEffect::SessionEnded {
            reason: SfuEndReason::PeerKicked,
            code: Some(CoreErrorCode::Forbidden),
            ..
        }
    )));
    assert_eq!(
        mgr.on_reconnect_media(
            &proto::ReconnectMedia {
                room_id: "room-g".to_owned(),
                jitter_ms: 0,
                reason: "RETRY".to_owned(),
            },
            303_000,
        )
        .expect_err("kicked cannot reconnect")
        .code(),
        CoreErrorCode::Forbidden
    );
}

#[test]
fn group_call_ends_when_reconnect_media_exceeds_5000ms_deadline() {
    // Arrange
    let mut mgr = SfuSessionManager::new("u-1", "dev-1");
    let _ = mgr
        .join_group_call(sample_group_input("room-2", 3, 120), 1_000)
        .expect("join 2");
    let _ = mgr
        .on_sfu_event(&sfu_event("room-2", "MEDIA_READY", "", b""), 1_100)
        .expect("ready 2");

    // Act
    let _ = mgr
        .on_reconnect_media(
            &proto::ReconnectMedia {
                room_id: "room-2".to_owned(),
                jitter_ms: 100,
                reason: "SERVER_DRAINING".to_owned(),
            },
            2_000,
        )
        .expect("reconnect 2");
    let _ = mgr.tick(2_100);
    let deadline = 2_000 + i64::try_from(RECONNECT_MEDIA_DEADLINE_MS).unwrap();
    assert!(mgr.tick(deadline).is_empty());
    let timeout_eff = mgr.tick(deadline + 1);

    // Assert
    assert_eq!(mgr.phase(), SfuSessionPhase::Ended);
    assert!(timeout_eff.iter().any(|e| matches!(
        e,
        SfuSessionEffect::SessionEnded {
            reason: SfuEndReason::ReconnectTimeout,
            ..
        }
    )));
}

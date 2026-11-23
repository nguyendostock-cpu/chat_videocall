//! Deterministic unit tests for Make-Before-Break P2P->SFU upgrades & rollback (`US-026`, `WP-24`).

use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_common::clock::Clock as _;
use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::push::CallCancelPushReason;

pub(super) use super::sfu_upgrade_fixtures::{
    SfuHarness, assert_p2p_ice_still_relays, establish_active_p2p, invite_third_party_and_get_id,
    new_sfu_harness, session_for, take_ws_has, upgrade_to_sfu_and_collect_tokens,
};

#[tokio::test]
async fn make_before_break_invite_third_party_keeps_p2p_until_accept_then_upgrades_to_sfu() {
    // Arrange
    let h = new_sfu_harness(1_760_000_000_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(1), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(2), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(3), Uuid::new_v4());
    establish_active_p2p(&h, "call-mbb-1", conv, &alice, &bob).await;
    h.invites.register_user(charlie.user_id, "Charlie").await;

    // Act 1: invite third party while keeping P2P active without allocating SFU room
    let inv_id = invite_third_party_and_get_id(&h, &alice, "call-mbb-1", charlie.user_id).await;
    assert!(!inv_id.is_empty());
    assert!(h.manager.has_pending_upgrade("call-mbb-1"));
    assert_eq!(h.backend.allocate_count(), 0);
    assert_eq!(h.push.take_incoming().len(), 1);
    assert_p2p_ice_still_relays(&h, "call-mbb-1", &alice, bob.user_id).await;

    // Act 2: Charlie accepts -> allocates SFU room and issues verified tokens to all 3 peers
    h.manager
        .handle_signal(
            &charlie,
            wire_payload::Body::CallAnswer(proto::CallAnswer {
                call_id: inv_id,
                callee_device_id: String::new(),
                sdp_answer: String::new(),
            }),
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(h.backend.allocate_count(), 1);
    assert_eq!(h.manager.active_sfu_room_count(), 1);
    assert!(!h.manager.has_pending_upgrade("call-mbb-1"));

    let frames = h.ws.take();
    let verifier = h.signer.to_verifier().unwrap();
    let now_unix = h.clock.now_unix_secs();
    let mut upgrade_count = 0;
    for f in &frames {
        if let Some(wire_payload::Body::CallUpgradeToSfu(up)) = &f.payload.body {
            upgrade_count += 1;
            assert_eq!(up.sfu_signaling_endpoint, "wss://chat.example.com/v1/ws");
            assert_eq!(up.participant_user_ids.len(), 3);
            let claims = verifier
                .verify_join_token(&up.call_join_token, &up.room_id, now_unix + 5)
                .expect("issued upgrade CallJoinToken must verify");
            assert_eq!(claims.sub, f.target.user_id());
        }
    }
    assert_eq!(upgrade_count, 3);
    assert_eq!(h.push.take_cancels().len(), 1);
}

#[tokio::test]
async fn make_before_break_reject_and_45s_timeout_rollback_sfu_and_keep_p2p_alive() {
    // Arrange
    let h = new_sfu_harness(100_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(1), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(2), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(3), Uuid::new_v4());
    establish_active_p2p(&h, "call-rb-1", conv, &alice, &bob).await;
    h.invites.register_user(charlie.user_id, "Charlie").await;

    // Act & Assert 1: Charlie rejects -> rollback upgrade, P2P stays alive
    let inv_id = invite_third_party_and_get_id(&h, &alice, "call-rb-1", charlie.user_id).await;
    h.manager
        .handle_signal(
            &charlie,
            wire_payload::Body::CallReject(proto::CallReject {
                call_id: inv_id,
                reason: "DECLINED".to_owned(),
            }),
        )
        .await
        .unwrap();
    assert!(!h.manager.has_pending_upgrade("call-rb-1"));
    assert_eq!(h.backend.allocate_count(), 0);
    assert!(take_ws_has(&h, |b| matches!(
        b,
        wire_payload::Body::CallReject(r) if r.reason == "DECLINED"
    )));
    assert_p2p_ice_still_relays(&h, "call-rb-1", &alice, bob.user_id).await;

    // Act & Assert 2: 45s timeout -> rollback upgrade, P2P stays alive
    let _second_inv = invite_third_party_and_get_id(&h, &alice, "call-rb-1", charlie.user_id).await;
    let _drained_cancels = h.push.take_cancels();

    h.clock.set(Utc.timestamp_millis_opt(144_999).unwrap());
    assert_eq!(h.manager.sweep_expired_ringing().await, 0);
    h.clock.set(Utc.timestamp_millis_opt(145_000).unwrap());
    assert_eq!(h.manager.sweep_expired_ringing().await, 1);
    assert!(!h.manager.has_pending_upgrade("call-rb-1"));
    assert_eq!(h.backend.allocate_count(), 0);
    assert!(take_ws_has(&h, |b| matches!(
        b,
        wire_payload::Body::CallTimeout(_)
    )));
    assert!(matches!(
        h.push.take_cancels().as_slice(),
        [c] if c.reason == CallCancelPushReason::Timeout
    ));
    assert_p2p_ice_still_relays(&h, "call-rb-1", &bob, alice.user_id).await;
}

#[tokio::test]
async fn make_before_break_room_capacity_reached_rolls_back_and_keeps_p2p_and_blocks_user() {
    // Arrange
    let h = new_sfu_harness(200_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(1), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(2), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(3), Uuid::new_v4());
    establish_active_p2p(&h, "call-cap-1", conv, &alice, &bob).await;
    h.invites.register_user(charlie.user_id, "Charlie").await;

    // Act & Assert 1: inviting > 16 total participants fails immediately
    let too_many: Vec<String> = (10..25_u128)
        .map(|n| Uuid::from_u128(n).to_string())
        .collect();
    let cap_err = h
        .manager
        .handle_signal(
            &alice,
            wire_payload::Body::CallInviteThirdParty(proto::CallInviteThirdParty {
                call_id: "call-cap-1".to_owned(),
                invite_user_ids: too_many,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(cap_err.error_code(), ErrorCode::RoomCapacityReached);

    // Act & Assert 2: SFU allocate RoomCapacityReached rolls back cleanly and keeps P2P
    h.backend.set_fail_allocate_capacity(true);
    let inv_id = invite_third_party_and_get_id(&h, &alice, "call-cap-1", charlie.user_id).await;
    let err = h
        .manager
        .handle_signal(
            &charlie,
            wire_payload::Body::CallAnswer(proto::CallAnswer {
                call_id: inv_id,
                callee_device_id: String::new(),
                sdp_answer: String::new(),
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::RoomCapacityReached);
    assert_eq!(h.backend.close_count(), 1);
    assert_eq!(h.manager.active_sfu_room_count(), 0);
    assert!(take_ws_has(&h, |b| matches!(
        b,
        wire_payload::Body::CallCancel(c) if c.reason == "ROOM_CAPACITY_REACHED"
    )));
    assert_p2p_ice_still_relays(&h, "call-cap-1", &alice, bob.user_id).await;
}

#[tokio::test]
async fn make_before_break_blocks_invite_when_blocked_with_existing_participant() {
    // Arrange
    let h = new_sfu_harness(250_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(1), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(2), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(3), Uuid::new_v4());
    establish_active_p2p(&h, "call-blk-1", conv, &alice, &bob).await;
    h.invites.register_user(charlie.user_id, "Charlie").await;
    h.invites.add_block(bob.user_id, charlie.user_id).await;

    // Act
    let blk_err = h
        .manager
        .handle_signal(
            &alice,
            wire_payload::Body::CallInviteThirdParty(proto::CallInviteThirdParty {
                call_id: "call-blk-1".to_owned(),
                invite_user_ids: vec![charlie.user_id.to_string()],
            }),
        )
        .await
        .unwrap_err();

    // Assert
    assert_eq!(blk_err.error_code(), ErrorCode::Forbidden);
}

async fn send_sfu_join(
    h: &SfuHarness,
    sess: &crate::ws::AuthenticatedSession,
    room_id: &str,
    tok: String,
) {
    let req = proto::SfuControlRequest {
        room_id: room_id.to_owned(),
        action: "JOIN".to_owned(),
        call_join_token: tok,
        json_params: b"{}".to_vec(),
    };
    h.manager
        .handle_signal(sess, wire_payload::Body::SfuControlRequest(req))
        .await
        .unwrap();
}

#[tokio::test]
async fn make_before_break_cutover_releases_p2p_session_so_future_calls_are_not_busy() {
    let h = new_sfu_harness(300_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(31), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(32), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(33), Uuid::new_v4());
    let mut tokens =
        upgrade_to_sfu_and_collect_tokens(&h, "call-cutover-1", conv, &alice, &bob, &charlie).await;
    let (room_id, alice_tok) = tokens.remove(&alice.user_id).unwrap();
    let (_, bob_tok) = tokens.remove(&bob.user_id).unwrap();

    // P2P session remains active while only Alice has joined SFU (Make-Before-Break).
    send_sfu_join(&h, &alice, &room_id, alice_tok).await;
    let _ = h.ws.take();
    assert!(h.manager.is_user_in_call(alice.user_id) && h.manager.is_user_in_call(bob.user_id));
    assert_p2p_ice_still_relays(&h, "call-cutover-1", &alice, bob.user_id).await;

    // Act: Bob joins SFU -> cutover completes -> old P2P session is released from CallRegistry.
    send_sfu_join(&h, &bob, &room_id, bob_tok).await;
    let _ = h.ws.take();

    // Assert: neither Alice nor Bob is stuck Busy; a new 1-1 P2P CallInvite succeeds.
    assert!(!h.manager.is_user_in_call(alice.user_id) && !h.manager.is_user_in_call(bob.user_id));
    assert_eq!(h.manager.active_call_count(), 0);
    let inv2 = proto::CallInvite {
        call_id: "call-after-cutover-2".to_owned(),
        conversation_id: conv.to_string(),
        media_kind: proto::CallMediaKind::Audio as i32,
        sdp_offer: "v=0".to_owned(),
        ..proto::CallInvite::default()
    };
    h.manager
        .handle_signal(&alice, wire_payload::Body::CallInvite(inv2))
        .await
        .unwrap();
    let frames = h.ws.take();
    assert!(frames.iter().any(|f| matches!(
        &f.payload.body,
        Some(wire_payload::Body::CallInvite(inv)) if inv.call_id == "call-after-cutover-2"
    )));
    assert!(
        !frames
            .iter()
            .any(|f| matches!(f.payload.body, Some(wire_payload::Body::CallBusy(_))))
    );
}

#[tokio::test]
async fn closing_upgraded_sfu_room_before_cutover_releases_linked_p2p_session() {
    let h = new_sfu_harness(350_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(41), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(42), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(43), Uuid::new_v4());
    let mut tokens =
        upgrade_to_sfu_and_collect_tokens(&h, "call-close-1", conv, &alice, &bob, &charlie).await;
    let (room_id, _) = tokens.remove(&alice.user_id).unwrap();
    assert!(h.manager.is_user_in_call(alice.user_id));

    h.manager.close_sfu_room(&room_id).await.unwrap();
    assert!(!h.manager.is_user_in_call(alice.user_id));
    assert!(!h.manager.is_user_in_call(bob.user_id));
}

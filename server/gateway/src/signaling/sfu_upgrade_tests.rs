//! Deterministic unit tests for Make-Before-Break P2P->SFU upgrades & rollback (`US-026`, `WP-24`).

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{TimeZone, Utc};
use governor::clock::FakeRelativeClock;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::config::SfuConfig;
use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::middleware::RateLimitState;
use crate::modules::calls::{
    CallJoinTokenSigner, DEFAULT_SFU_TOKEN_AUDIENCE, DEFAULT_SFU_TOKEN_ISSUER,
};
use crate::push::CallCancelPushReason;
use crate::ws::{AuthenticatedSession, FramePriority};

use super::manager::{CallSignalingDeps, CallSignalingManager};
use super::sfu_harness_tests::{
    MockCallEventRecorder, MockDirectRoomChecker, MockPushPort, MockSfuBackend, MockWsDeliverer,
};
use super::sfu_repo::InMemorySfuInviteChecker;
use super::sfu_types::SfuUpgradeDeps;

pub(super) struct SfuHarness {
    pub(super) manager: CallSignalingManager,
    rooms: Arc<MockDirectRoomChecker>,
    pub(super) ws: Arc<MockWsDeliverer>,
    push: Arc<MockPushPort>,
    clock: Arc<FixedClock>,
    backend: Arc<MockSfuBackend>,
    signer: Arc<CallJoinTokenSigner>,
    invites: Arc<InMemorySfuInviteChecker>,
}

pub(super) fn new_sfu_harness(start_ms: i64) -> SfuHarness {
    let rooms = Arc::new(MockDirectRoomChecker::default());
    let rate_limiter = Arc::new(RateLimitState::with_clock(
        FakeRelativeClock::default(),
        1_000,
    ));
    let ws = Arc::new(MockWsDeliverer::default());
    let push = Arc::new(MockPushPort::default());
    let recorder = Arc::new(MockCallEventRecorder::default());
    let clock = Arc::new(FixedClock::new(Utc.timestamp_millis_opt(start_ms).unwrap()));
    let backend = Arc::new(MockSfuBackend::default());
    let signer = Arc::new(CallJoinTokenSigner::from_seed(
        [0x55_u8; 32],
        DEFAULT_SFU_TOKEN_ISSUER,
        DEFAULT_SFU_TOKEN_AUDIENCE,
    ));
    let verifier = Arc::new(signer.to_verifier().unwrap());
    let invites = Arc::new(InMemorySfuInviteChecker::new());
    let sfu_cfg = Arc::new(SfuConfig {
        enabled: true,
        signaling_endpoint: "wss://chat.example.com/v1/ws".to_owned(),
        ..SfuConfig::default()
    });
    let manager = CallSignalingManager::new(CallSignalingDeps::with_default_timeout(
        rooms.clone(),
        rate_limiter,
        ws.clone(),
        push.clone(),
        recorder,
        clock.clone(),
    ))
    .with_sfu(SfuUpgradeDeps::new(
        sfu_cfg,
        backend.clone(),
        signer.clone(),
        verifier,
        invites.clone(),
    ));
    SfuHarness {
        manager,
        rooms,
        ws,
        push,
        clock,
        backend,
        signer,
        invites,
    }
}

pub(super) fn session_for(user_id: Uuid, device_id: Uuid) -> AuthenticatedSession {
    AuthenticatedSession {
        conn_id: Uuid::new_v4(),
        user_id,
        device_id,
        session_ver: 1,
        supports_zstd: true,
        protocol_version: 1,
        platform: proto::Platform::Linux,
        app_version: "0.3.0".to_owned(),
    }
}

async fn establish_active_p2p(
    h: &SfuHarness,
    call_id: &str,
    conv_id: Uuid,
    alice_sess: &AuthenticatedSession,
    bob_sess: &AuthenticatedSession,
) {
    h.rooms
        .register_direct(conv_id, alice_sess.user_id, bob_sess.user_id);
    h.invites.register_user(alice_sess.user_id, "Alice").await;
    h.invites.register_user(bob_sess.user_id, "Bob").await;

    h.manager
        .handle_signal(
            alice_sess,
            wire_payload::Body::CallInvite(proto::CallInvite {
                call_id: call_id.to_owned(),
                conversation_id: conv_id.to_string(),
                caller_user_id: String::new(),
                caller_device_id: String::new(),
                media_kind: proto::CallMediaKind::Video as i32,
                sdp_offer: "v=0\r\no=- 1 2 IN IP4 198.51.100.1\r\n".to_owned(),
                created_at_ms: 0,
            }),
        )
        .await
        .unwrap();
    h.manager
        .handle_signal(
            bob_sess,
            wire_payload::Body::CallAnswer(proto::CallAnswer {
                call_id: call_id.to_owned(),
                callee_device_id: String::new(),
                sdp_answer: "v=0\r\nanswer".to_owned(),
            }),
        )
        .await
        .unwrap();
    let _ = h.ws.take();
    let _ = h.push.take_incoming();
    let _ = h.push.take_cancels();
}

async fn invite_third_party_and_get_id(
    h: &SfuHarness,
    sender: &AuthenticatedSession,
    call_id: &str,
    invitee: Uuid,
) -> String {
    h.manager
        .handle_signal(
            sender,
            wire_payload::Body::CallInviteThirdParty(proto::CallInviteThirdParty {
                call_id: call_id.to_owned(),
                invite_user_ids: vec![invitee.to_string()],
            }),
        )
        .await
        .unwrap();
    let frames = h.ws.take();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].priority, FramePriority::Control);
    match &frames[0].payload.body {
        Some(wire_payload::Body::CallInvite(inv)) => inv.call_id.clone(),
        _ => String::new(),
    }
}

pub(super) async fn upgrade_to_sfu_and_collect_tokens(
    h: &SfuHarness,
    call_id: &str,
    conv: Uuid,
    alice: &AuthenticatedSession,
    bob: &AuthenticatedSession,
    charlie: &AuthenticatedSession,
) -> HashMap<Uuid, (String, String)> {
    establish_active_p2p(h, call_id, conv, alice, bob).await;
    h.invites.register_user(charlie.user_id, "Charlie").await;
    let inv_id = invite_third_party_and_get_id(h, alice, call_id, charlie.user_id).await;
    assert!(!inv_id.is_empty());
    h.manager
        .handle_signal(
            charlie,
            wire_payload::Body::CallAnswer(proto::CallAnswer {
                call_id: inv_id,
                callee_device_id: String::new(),
                sdp_answer: String::new(),
            }),
        )
        .await
        .unwrap();
    let mut tokens = HashMap::new();
    for f in h.ws.take() {
        assert_eq!(f.priority, FramePriority::Control);
        if let Some(wire_payload::Body::CallUpgradeToSfu(up)) = f.payload.body {
            assert!(f.target.device_id().is_some());
            tokens.insert(f.target.user_id(), (up.room_id, up.call_join_token));
        }
    }
    tokens
}

async fn assert_p2p_ice_still_relays(
    h: &SfuHarness,
    call_id: &str,
    sender: &AuthenticatedSession,
    expected_peer_id: Uuid,
) {
    h.manager
        .handle_signal(
            sender,
            wire_payload::Body::CallIceCandidate(proto::CallIceCandidate {
                call_id: call_id.to_owned(),
                candidate: "candidate:1 1 UDP 2122252543 198.51.100.42 54321 typ host".to_owned(),
                sdp_mid: "0".to_owned(),
                sdp_mline_index: 0,
            }),
        )
        .await
        .unwrap();
    let frames = h.ws.take();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].priority, FramePriority::Control);
    assert_eq!(frames[0].target.user_id(), expected_peer_id);
}

fn take_ws_has(h: &SfuHarness, pred: impl Fn(&wire_payload::Body) -> bool) -> bool {
    h.ws.take()
        .iter()
        .any(|f| f.payload.body.as_ref().is_some_and(&pred))
}

#[tokio::test]
async fn make_before_break_invite_third_party_keeps_p2p_until_accept_then_upgrades_to_sfu() {
    let h = new_sfu_harness(1_760_000_000_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(1), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(2), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(3), Uuid::new_v4());
    establish_active_p2p(&h, "call-mbb-1", conv, &alice, &bob).await;
    h.invites.register_user(charlie.user_id, "Charlie").await;

    let inv_id = invite_third_party_and_get_id(&h, &alice, "call-mbb-1", charlie.user_id).await;
    assert!(!inv_id.is_empty());
    assert!(h.manager.has_pending_upgrade("call-mbb-1"));
    assert_eq!(h.backend.allocate_count(), 0);
    assert_eq!(h.push.take_incoming().len(), 1);
    assert_p2p_ice_still_relays(&h, "call-mbb-1", &alice, bob.user_id).await;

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
    let h = new_sfu_harness(100_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(1), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(2), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(3), Uuid::new_v4());
    establish_active_p2p(&h, "call-rb-1", conv, &alice, &bob).await;
    h.invites.register_user(charlie.user_id, "Charlie").await;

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

    let _ = invite_third_party_and_get_id(&h, &alice, "call-rb-1", charlie.user_id).await;
    let _ = h.push.take_cancels();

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
    let h = new_sfu_harness(200_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(1), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(2), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(3), Uuid::new_v4());
    establish_active_p2p(&h, "call-cap-1", conv, &alice, &bob).await;
    h.invites.register_user(charlie.user_id, "Charlie").await;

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
    let h = new_sfu_harness(250_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(1), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(2), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(3), Uuid::new_v4());
    establish_active_p2p(&h, "call-blk-1", conv, &alice, &bob).await;
    h.invites.register_user(charlie.user_id, "Charlie").await;
    h.invites.add_block(bob.user_id, charlie.user_id).await;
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
    assert_eq!(blk_err.error_code(), ErrorCode::Forbidden);
}

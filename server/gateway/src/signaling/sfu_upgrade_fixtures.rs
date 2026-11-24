//! Shared SFU upgrade harness and assertion fixtures for `sfu_upgrade_tests` and `sfu_control_tests`.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{TimeZone, Utc};
use governor::clock::FakeRelativeClock;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::SfuConfig;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::middleware::RateLimitState;
use crate::modules::calls::{
    CallJoinTokenSigner, DEFAULT_SFU_TOKEN_AUDIENCE, DEFAULT_SFU_TOKEN_ISSUER,
};
use crate::ws::{AuthenticatedSession, FramePriority};

use super::manager::{CallSignalingDeps, CallSignalingManager};
use super::sfu_harness_tests::{
    MockCallEventRecorder, MockDirectRoomChecker, MockPushPort, MockSfuBackend, MockWsDeliverer,
};
use super::sfu_repo::InMemorySfuInviteChecker;
use super::sfu_types::SfuUpgradeDeps;

pub(super) struct SfuHarness {
    pub(super) manager: CallSignalingManager,
    pub(super) rooms: Arc<MockDirectRoomChecker>,
    pub(super) ws: Arc<MockWsDeliverer>,
    pub(super) push: Arc<MockPushPort>,
    pub(super) clock: Arc<FixedClock>,
    pub(super) backend: Arc<MockSfuBackend>,
    pub(super) signer: Arc<CallJoinTokenSigner>,
    pub(super) invites: Arc<InMemorySfuInviteChecker>,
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
        capabilities: crate::ws::session::SessionCapabilities::default(),
    }
}

pub(super) async fn establish_active_p2p(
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
    let _drained_ws = h.ws.take();
    let _drained_incoming = h.push.take_incoming();
    let _drained_cancels = h.push.take_cancels();
}

pub(super) async fn invite_third_party_and_get_id(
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

pub(super) async fn assert_p2p_ice_still_relays(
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

pub(super) fn take_ws_has(h: &SfuHarness, pred: impl Fn(&wire_payload::Body) -> bool) -> bool {
    h.ws.take()
        .iter()
        .any(|f| f.payload.body.as_ref().is_some_and(&pred))
}

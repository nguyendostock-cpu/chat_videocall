//! SFU-enabled dispatch harness and P2P->SFU upgrade fixtures for `ws_dispatch` unit tests.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::PushDispatchConfig;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::broker::{DEFAULT_TOPIC_CAPACITY, InProcessBroker};
use chat_sync_engine::group_fanout::InMemoryGroupFanoutStore;
use chat_sync_engine::seq_allocator::SeqAllocator;
use chat_sync_engine::tombstone::InMemoryTombstoneStore;

use crate::circuit_breaker::ExternalCircuitBreakers;
use crate::middleware::RateLimitState;
use crate::modules::blocks::InMemoryBlocksRepository;
use crate::modules::conversations::{
    ConversationsRepository as _, InMemoryConversationsRepository,
};
use crate::modules::e2ee::InMemoryE2eeRepository;
use crate::modules::media::InMemoryMediaRepository;
use crate::push::{BlockCheckPort, InMemoryPushRepository, PushDispatcher, PushTargetLookup};
use crate::signaling::{
    CallEventRecorder, CallRateLimiter, CallSignalingDeps, CallSignalingManager, DirectRoomChecker,
    FacadeDirectRoomChecker, PushPort, SyncEngineCallEventRecorder, WsDeliverer, WsHubDeliverer,
};
use crate::ws::{
    AuthenticatedSession, ConnectionRegistration, WsCommandDispatcher as _, WsHub, codec,
};

use super::fixtures::{TestDispatcher, build_dispatcher};
use super::stores::{MockSeqStore, NoopPushTransport};

pub(super) async fn build_sfu_dispatch_harness()
-> (Arc<WsHub>, TestDispatcher, Uuid, Uuid, Uuid, Uuid) {
    let clock = Arc::new(FixedClock::new(
        Utc.with_ymd_and_hms(2026, 11, 23, 12, 0, 0).unwrap(),
    ));
    let clock_dyn: Arc<dyn chat_common::clock::Clock> = clock.clone();
    let hub = Arc::new(WsHub::new(None, Arc::clone(&clock_dyn)));
    let broker = Arc::new(InProcessBroker::new(DEFAULT_TOPIC_CAPACITY));
    let blocks = Arc::new(InMemoryBlocksRepository::new());
    let conversations = Arc::new(InMemoryConversationsRepository::with_block_checker(
        Arc::clone(&blocks) as Arc<dyn crate::modules::blocks::UserBlockChecker>,
    ));
    let tombstones = Arc::new(InMemoryTombstoneStore::new());
    let fanout_store = Arc::new(InMemoryGroupFanoutStore::new());
    let media = Arc::new(InMemoryMediaRepository::new());
    let e2ee = Arc::new(InMemoryE2eeRepository::new());
    let rate_limiter = Arc::new(RateLimitState::new());
    let seq_allocator = Arc::new(SeqAllocator::new(
        MockSeqStore::default(),
        Arc::clone(&clock_dyn),
    ));
    let (call_signaling, invites) = build_sfu_call_signaling(
        Arc::clone(&conversations),
        Arc::clone(&blocks),
        Arc::clone(&rate_limiter),
        &hub,
        Arc::clone(&seq_allocator),
        &clock_dyn,
    );
    let (alice, bob, charlie) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    for (uid, label) in [(alice, "Alice"), (bob, "Bob"), (charlie, "Charlie")] {
        conversations.register_user(uid, label, label).await;
        blocks.register_user(uid, label, label).await;
        invites.register_user(uid, label).await;
    }
    let dm = conversations
        .create_direct(alice, bob, clock_dyn.now_utc())
        .await
        .unwrap();
    let dispatcher = build_dispatcher(
        &hub,
        &broker,
        &conversations,
        &media,
        &e2ee,
        &blocks,
        rate_limiter,
        seq_allocator,
        &tombstones,
        &fanout_store,
        call_signaling,
        clock_dyn,
    );
    (hub, dispatcher, dm.conversation.id, alice, bob, charlie)
}

pub(super) async fn establish_p2p_call(
    dispatcher: &TestDispatcher,
    alice_sess: &AuthenticatedSession,
    bob_sess: &AuthenticatedSession,
    alice_reg: &mut ConnectionRegistration,
    bob_reg: &mut ConnectionRegistration,
    conv_id: Uuid,
) -> String {
    let call_id = Uuid::now_v7().to_string();
    let inv = proto::CallInvite {
        call_id: call_id.clone(),
        conversation_id: conv_id.to_string(),
        media_kind: proto::CallMediaKind::Video as i32,
        sdp_offer: "v=0".to_owned(),
        ..proto::CallInvite::default()
    };
    dispatcher
        .dispatch(
            alice_sess,
            1,
            proto::WirePayload {
                body: Some(wire_payload::Body::CallInvite(inv)),
            },
        )
        .await
        .unwrap();
    let _inv_received = bob_reg.receiver.recv().await.unwrap();
    let ans = proto::CallAnswer {
        call_id: call_id.clone(),
        callee_device_id: bob_sess.device_id.to_string(),
        sdp_answer: "v=0".to_owned(),
    };
    dispatcher
        .dispatch(
            bob_sess,
            2,
            proto::WirePayload {
                body: Some(wire_payload::Body::CallAnswer(ans)),
            },
        )
        .await
        .unwrap();
    let _ans_received = alice_reg.receiver.recv().await.unwrap();
    call_id
}

pub(super) async fn upgrade_third_party_to_sfu(
    dispatcher: &TestDispatcher,
    alice_sess: &AuthenticatedSession,
    charlie_sess: &AuthenticatedSession,
    alice_reg: &mut ConnectionRegistration,
    charlie_reg: &mut ConnectionRegistration,
    call_id: String,
    charlie_id: Uuid,
) -> proto::CallUpgradeToSfu {
    dispatcher
        .dispatch(
            alice_sess,
            3,
            proto::WirePayload {
                body: Some(wire_payload::Body::CallInviteThirdParty(
                    proto::CallInviteThirdParty {
                        call_id,
                        invite_user_ids: vec![charlie_id.to_string()],
                    },
                )),
            },
        )
        .await
        .unwrap();
    let charlie_inv = charlie_reg.receiver.recv().await.unwrap();
    let inv_payload = codec::decode_envelope(&charlie_inv.bytes).unwrap();
    let upgrade_call_id = match inv_payload.payload.body {
        Some(wire_payload::Body::CallInvite(inv)) => Some(inv.call_id),
        _ => None,
    }
    .unwrap();
    dispatcher
        .dispatch(
            charlie_sess,
            4,
            proto::WirePayload {
                body: Some(wire_payload::Body::CallAnswer(proto::CallAnswer {
                    call_id: upgrade_call_id,
                    callee_device_id: charlie_sess.device_id.to_string(),
                    sdp_answer: "v=0".to_owned(),
                })),
            },
        )
        .await
        .unwrap();
    let alice_up_env =
        codec::decode_envelope(&alice_reg.receiver.recv().await.unwrap().bytes).unwrap();
    match alice_up_env.payload.body {
        Some(wire_payload::Body::CallUpgradeToSfu(up)) => Some(up),
        _ => None,
    }
    .unwrap()
}

fn build_test_sfu_deps(
    clock: &Arc<dyn chat_common::clock::Clock>,
) -> (
    crate::signaling::SfuUpgradeDeps,
    Arc<crate::signaling::InMemorySfuInviteChecker>,
) {
    let sfu_cfg = Arc::new(chat_common::config::SfuConfig {
        enabled: true,
        signaling_endpoint: "wss://chat.example.com/v1/ws".to_owned(),
        udp_port_min: 0,
        udp_port_max: 0,
        ..chat_common::config::SfuConfig::default()
    });
    let signer = Arc::new(crate::modules::calls::CallJoinTokenSigner::from_seed(
        [12_u8; 32],
        crate::modules::calls::DEFAULT_SFU_TOKEN_ISSUER,
        crate::modules::calls::DEFAULT_SFU_TOKEN_AUDIENCE,
    ));
    let verifier = Arc::new(signer.to_verifier().unwrap());
    let backend = Arc::new(
        chat_sfu_node::SfuRouterBackend::from_sfu_config(
            &sfu_cfg,
            (*verifier).clone(),
            Arc::clone(clock),
        )
        .unwrap(),
    ) as Arc<dyn chat_sfu_node::SfuMediaBackend>;
    let invites = Arc::new(crate::signaling::InMemorySfuInviteChecker::new());
    let deps = crate::signaling::SfuUpgradeDeps::new(
        sfu_cfg,
        backend,
        signer,
        verifier,
        Arc::clone(&invites) as Arc<dyn crate::signaling::SfuInviteChecker>,
    );
    (deps, invites)
}

#[allow(clippy::too_many_arguments)]
fn build_sfu_call_signaling(
    conversations: Arc<InMemoryConversationsRepository>,
    blocks: Arc<InMemoryBlocksRepository>,
    rate_limiter: Arc<RateLimitState>,
    hub: &Arc<WsHub>,
    seq_allocator: Arc<SeqAllocator<MockSeqStore>>,
    clock: &Arc<dyn chat_common::clock::Clock>,
) -> (
    Arc<CallSignalingManager>,
    Arc<crate::signaling::InMemorySfuInviteChecker>,
) {
    let (sfu_deps, invites) = build_test_sfu_deps(clock);
    let push_repo = Arc::new(InMemoryPushRepository::new());
    let breakers = ExternalCircuitBreakers::with_defaults(Arc::clone(clock)).unwrap();
    let push = Arc::new(PushDispatcher::with_transport(
        PushDispatchConfig::default(),
        Arc::clone(&push_repo) as Arc<dyn PushTargetLookup>,
        push_repo as Arc<dyn BlockCheckPort>,
        breakers,
        Arc::new(NoopPushTransport),
        Arc::clone(clock),
    ));
    let deps = CallSignalingDeps::with_default_timeout(
        Arc::new(FacadeDirectRoomChecker::new(conversations, blocks)) as Arc<dyn DirectRoomChecker>,
        rate_limiter as Arc<dyn CallRateLimiter>,
        Arc::new(WsHubDeliverer::new(Arc::clone(hub))) as Arc<dyn WsDeliverer>,
        push as Arc<dyn PushPort>,
        Arc::new(SyncEngineCallEventRecorder::new(seq_allocator)) as Arc<dyn CallEventRecorder>,
        Arc::clone(clock),
    );
    let mgr = Arc::new(CallSignalingManager::new(deps).with_sfu(sfu_deps));
    (mgr, invites)
}

//! Shared harness and session fixtures for `ws_dispatch` unit tests.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::config::{PushDispatchConfig, RuntimeConfig, RuntimeConfigStore};
use chat_common::storage::LocalFsStorage;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::broker::{DEFAULT_TOPIC_CAPACITY, InProcessBroker};
use chat_sync_engine::group_fanout::{GroupFanoutService, InMemoryGroupFanoutStore};
use chat_sync_engine::seq_allocator::SeqAllocator;
use chat_sync_engine::tombstone::{
    DEFAULT_TOMBSTONE_RETENTION_DAYS, InMemoryTombstoneStore, TombstoneService,
};
use chat_sync_engine::watermark::WatermarkSyncService;

use crate::circuit_breaker::ExternalCircuitBreakers;
use crate::middleware::RateLimitState;
use crate::modules::blocks::InMemoryBlocksRepository;
use crate::modules::conversations::{
    ConversationsRepository as _, InMemoryConversationsRepository,
};
use crate::modules::e2ee::{E2eeRepository, InMemoryE2eeRepository};
use crate::modules::media::InMemoryMediaRepository;
use crate::push::{BlockCheckPort, InMemoryPushRepository, PushDispatcher, PushTargetLookup};
use crate::signaling::{
    CallEventRecorder, CallRateLimiter, CallSignalingDeps, CallSignalingManager, DirectRoomChecker,
    FacadeDirectRoomChecker, PushPort, SyncEngineCallEventRecorder, WsDeliverer, WsHubDeliverer,
};
use crate::ws::{AuthenticatedSession, ConnectionRegistration, RegisteredSessionInfo, WsHub};

use super::super::{GatewayWsDeps, GatewayWsDispatcher};
use super::stores::{
    MockSeqStore, MockWatermarkStore, NoopPushTransport, SharedFanoutStore, SharedTombstoneStore,
};

pub(super) type TestDispatcher =
    GatewayWsDispatcher<MockSeqStore, MockWatermarkStore, SharedTombstoneStore, SharedFanoutStore>;

pub(super) struct TestHarness {
    pub(super) dispatcher: TestDispatcher,
    pub(super) hub: Arc<WsHub>,
    pub(super) conversations: Arc<InMemoryConversationsRepository>,
    pub(super) media: Arc<InMemoryMediaRepository>,
    pub(super) e2ee: Arc<InMemoryE2eeRepository>,
    pub(super) blocks: Arc<InMemoryBlocksRepository>,
    pub(super) tombstones: Arc<InMemoryTombstoneStore>,
    pub(super) fanout_store: Arc<InMemoryGroupFanoutStore>,
    pub(super) clock: Arc<FixedClock>,
}

pub(super) fn build_harness() -> TestHarness {
    let clock = Arc::new(FixedClock::new(
        Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap(),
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
    let call_signaling = build_test_call_signaling(
        &conversations,
        &blocks,
        &rate_limiter,
        &hub,
        &seq_allocator,
        &clock_dyn,
    );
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
    TestHarness {
        dispatcher,
        hub,
        conversations,
        media,
        e2ee,
        blocks,
        tombstones,
        fanout_store,
        clock,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_dispatcher(
    hub: &Arc<WsHub>,
    broker: &Arc<InProcessBroker>,
    conversations: &Arc<InMemoryConversationsRepository>,
    media: &Arc<InMemoryMediaRepository>,
    e2ee: &Arc<InMemoryE2eeRepository>,
    blocks: &Arc<InMemoryBlocksRepository>,
    rate_limiter: Arc<RateLimitState>,
    seq_allocator: Arc<SeqAllocator<MockSeqStore>>,
    tombstones: &Arc<InMemoryTombstoneStore>,
    fanout_store: &Arc<InMemoryGroupFanoutStore>,
    call_signaling: Arc<CallSignalingManager>,
    clock_dyn: Arc<dyn chat_common::clock::Clock>,
) -> TestDispatcher {
    let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
    let storage = Arc::new(LocalFsStorage::new(
        std::env::temp_dir().join("chat-gw-ws-dispatch-unit"),
        "http://127.0.0.1:0",
    ));
    GatewayWsDispatcher::new(GatewayWsDeps {
        hub: Arc::clone(hub),
        broker: Arc::clone(broker) as Arc<dyn chat_sync_engine::broker::MessageBroker>,
        conversations: Arc::clone(conversations)
            as Arc<dyn crate::modules::conversations::ConversationsRepository>,
        media: Arc::clone(media) as Arc<dyn crate::modules::media::MediaRepository>,
        block_checker: Arc::clone(blocks) as Arc<dyn crate::modules::blocks::UserBlockChecker>,
        rate_limiter,
        seq_allocator,
        watermark: Arc::new(WatermarkSyncService::new(
            MockWatermarkStore::default(),
            Arc::clone(&clock_dyn),
        )),
        tombstone: Arc::new(TombstoneService::new(
            SharedTombstoneStore(Arc::clone(tombstones)),
            storage,
            Arc::clone(broker) as Arc<dyn chat_sync_engine::broker::MessageBroker>,
            config_store,
            Arc::clone(&clock_dyn),
            DEFAULT_TOMBSTONE_RETENTION_DAYS,
        )),
        group_fanout: Arc::new(GroupFanoutService::new(
            SharedFanoutStore(Arc::clone(fanout_store)),
            Arc::clone(broker) as Arc<dyn chat_sync_engine::broker::MessageBroker>,
            50,
        )),
        call_signaling,
        e2ee: Some(Arc::clone(e2ee) as Arc<dyn E2eeRepository>),
        clock: clock_dyn,
    })
}

pub(super) fn make_session(user_id: Uuid) -> AuthenticatedSession {
    AuthenticatedSession {
        conn_id: Uuid::now_v7(),
        user_id,
        device_id: Uuid::now_v7(),
        session_ver: 1,
        supports_zstd: false,
        protocol_version: 1,
        platform: proto::Platform::Linux,
        app_version: "0.1.0".to_owned(),
        capabilities: crate::ws::session::SessionCapabilities::default(),
    }
}

pub(super) async fn setup_direct_room(h: &TestHarness) -> (Uuid, Uuid, Uuid) {
    let alice = Uuid::now_v7();
    let bob = Uuid::now_v7();
    let now = h.clock.now_utc();
    h.conversations.register_user(alice, "alice", "Alice").await;
    h.conversations.register_user(bob, "bob", "Bob").await;
    h.blocks.register_user(alice, "alice", "Alice").await;
    h.blocks.register_user(bob, "bob", "Bob").await;
    let dm = h
        .conversations
        .create_direct(alice, bob, now)
        .await
        .unwrap();
    let conv_id = dm.conversation.id;
    h.fanout_store.add_member(conv_id, alice, 1, 0).await;
    h.fanout_store.add_member(conv_id, bob, 1, 0).await;
    (alice, bob, conv_id)
}

pub(super) fn register_hub_session(
    hub: &WsHub,
    sess: &AuthenticatedSession,
) -> ConnectionRegistration {
    hub.register_connection(RegisteredSessionInfo {
        conn_id: sess.conn_id,
        user_id: sess.user_id,
        device_id: sess.device_id,
        session_ver: 1,
        supports_zstd: false,
    })
}

pub(super) fn text_send_payload(
    conv_id: Uuid,
    client_msg_id: Uuid,
    body: &str,
) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest {
                conversation_id: conv_id.to_string(),
                client_msg_id: client_msg_id.to_string(),
                msg_type: proto::MessageType::Text as i32,
                body_text: body.to_owned(),
                ..proto::SendMessageRequest::default()
            },
        )),
    }
}

fn build_test_call_signaling(
    conversations: &Arc<InMemoryConversationsRepository>,
    blocks: &Arc<InMemoryBlocksRepository>,
    rate_limiter: &Arc<RateLimitState>,
    hub: &Arc<WsHub>,
    seq_allocator: &Arc<SeqAllocator<MockSeqStore>>,
    clock: &Arc<dyn chat_common::clock::Clock>,
) -> Arc<CallSignalingManager> {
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
    Arc::new(CallSignalingManager::new(
        CallSignalingDeps::with_default_timeout(
            Arc::new(FacadeDirectRoomChecker::new(
                Arc::clone(conversations)
                    as Arc<dyn crate::modules::conversations::ConversationsRepository>,
                Arc::clone(blocks) as Arc<dyn crate::modules::blocks::UserBlockChecker>,
            )) as Arc<dyn DirectRoomChecker>,
            Arc::clone(rate_limiter) as Arc<dyn CallRateLimiter>,
            Arc::new(WsHubDeliverer::new(Arc::clone(hub))) as Arc<dyn WsDeliverer>,
            push as Arc<dyn PushPort>,
            Arc::new(SyncEngineCallEventRecorder::new(Arc::clone(seq_allocator)))
                as Arc<dyn CallEventRecorder>,
            Arc::clone(clock),
        ),
    ))
}

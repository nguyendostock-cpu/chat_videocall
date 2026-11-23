use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::config::{PushDispatchConfig, RuntimeConfig, RuntimeConfigStore};
use chat_common::error::AppError;
use chat_common::storage::{LocalFsStorage, StorageBackendKind};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::broker::{DEFAULT_TOPIC_CAPACITY, InProcessBroker};
use chat_sync_engine::group_fanout::{
    GroupFanoutService, GroupFanoutStore, InMemoryGroupFanoutStore,
};
use chat_sync_engine::seq_allocator::{
    AllocateMessageInput, AllocatedMessage, IdempotencyRecord, MessageKind, SeqAllocator, SeqStore,
};
use chat_sync_engine::tombstone::{
    DEFAULT_TOMBSTONE_RETENTION_DAYS, EditMessageInput, EditMessageOutcome, InMemoryMessageRecord,
    InMemoryTombstoneStore, PartitionPruneWindow, RevokeDbCommit, RevokeMessageInput,
    TombstoneService, TombstoneStore,
};
use chat_sync_engine::watermark::{
    LateralInlineTarget, NormalizedReadCursor, StoredMessageRow, StoredTombstoneRow,
    UserConversationState, WatermarkStore, WatermarkSyncService,
};

use crate::circuit_breaker::ExternalCircuitBreakers;
use crate::middleware::RateLimitState;
use crate::modules::blocks::{BlocksRepository as _, InMemoryBlocksRepository};
use crate::modules::conversations::{
    ConversationsRepository as _, InMemoryConversationsRepository,
};
use crate::modules::media::{
    InMemoryMediaRepository, MediaKindDto, MediaRepository as _, MediaUsageScope, NewMediaObject,
};
use crate::push::{
    BlockCheckPort, InMemoryPushRepository, PushDispatcher, PushHttpTransport, PushTargetLookup,
    PushTransportRequest,
};
use crate::signaling::{
    CallEventRecorder, CallRateLimiter, CallSignalingDeps, CallSignalingManager, DirectRoomChecker,
    FacadeDirectRoomChecker, PushPort, SyncEngineCallEventRecorder, WsDeliverer, WsHubDeliverer,
};
use crate::ws::{
    AuthenticatedSession, RegisteredSessionInfo, WsCommandDispatcher as _, WsHub, codec,
};

use super::{GatewayWsDeps, GatewayWsDispatcher};

#[derive(Debug, Default)]
struct MockSeqStore {
    next_seq: Mutex<HashMap<Uuid, u64>>,
    idem: Mutex<HashMap<(Uuid, Uuid, Uuid), IdempotencyRecord>>,
}

#[async_trait]
impl SeqStore for MockSeqStore {
    async fn lookup_idempotency(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        client_msg_id: Uuid,
    ) -> Result<Option<IdempotencyRecord>, AppError> {
        Ok(self
            .idem
            .lock()
            .await
            .get(&(conversation_id, sender_id, client_msg_id))
            .cloned())
    }

    async fn allocate_under_lock(
        &self,
        input: &AllocateMessageInput,
        server_msg_id: Uuid,
        now: DateTime<Utc>,
        _expires_at: DateTime<Utc>,
    ) -> Result<AllocatedMessage, AppError> {
        let mut seqs = self.next_seq.lock().await;
        let entry = seqs.entry(input.conversation_id).or_insert(0);
        *entry += 1;
        let seq_id = *entry;
        self.idem.lock().await.insert(
            (input.conversation_id, input.sender_id, input.client_msg_id),
            IdempotencyRecord {
                conversation_id: input.conversation_id,
                sender_id: input.sender_id,
                client_msg_id: input.client_msg_id,
                server_msg_id,
                timeline_epoch: 1,
                seq_id: i64::try_from(seq_id).unwrap(),
                msg_created_at: now,
            },
        );
        Ok(AllocatedMessage {
            conversation_id: input.conversation_id,
            client_msg_id: input.client_msg_id,
            server_msg_id,
            timeline_epoch: 1,
            seq_id,
            created_at: now,
            is_duplicate: false,
        })
    }
}

#[derive(Debug, Default)]
struct MockWatermarkStore {
    read_updates: Mutex<Vec<(Uuid, Vec<NormalizedReadCursor>)>>,
}

#[async_trait]
impl WatermarkStore for MockWatermarkStore {
    async fn fetch_user_conversations(
        &self,
        _user_id: Uuid,
    ) -> Result<Vec<UserConversationState>, AppError> {
        Ok(Vec::new())
    }

    async fn fetch_inline_messages_lateral(
        &self,
        _targets: &[LateralInlineTarget],
        _per_room_limit: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        Ok(Vec::new())
    }

    async fn fetch_tombstones_since(
        &self,
        _conversation_ids: &[Uuid],
        _last_tombstone_id: u64,
    ) -> Result<Vec<StoredTombstoneRow>, AppError> {
        Ok(Vec::new())
    }

    async fn fetch_edited_messages_since(
        &self,
        _conversation_ids: &[Uuid],
        _since_utc: DateTime<Utc>,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        Ok(Vec::new())
    }

    async fn apply_sorted_read_acks(
        &self,
        user_id: Uuid,
        sorted_cursors: &[NormalizedReadCursor],
    ) -> Result<u64, AppError> {
        self.read_updates
            .lock()
            .await
            .push((user_id, sorted_cursors.to_vec()));
        Ok(sorted_cursors.len() as u64)
    }

    async fn is_conversation_member(
        &self,
        _conversation_id: Uuid,
        _user_id: Uuid,
    ) -> Result<bool, AppError> {
        Ok(true)
    }

    async fn fetch_delta_range_rows(
        &self,
        _conversation_id: Uuid,
        _timeline_epoch: u32,
        _from_seq_inclusive: u64,
        _to_seq_inclusive: u64,
        _limit_plus_one: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        Ok(Vec::new())
    }
}

#[derive(Debug, Clone)]
struct SharedTombstoneStore(Arc<InMemoryTombstoneStore>);

#[async_trait]
impl TombstoneStore for SharedTombstoneStore {
    async fn edit_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &EditMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        edit_window_secs: u64,
    ) -> Result<EditMessageOutcome, AppError> {
        self.0
            .edit_message_tx(actor_user_id, input, window, now, edit_window_secs)
            .await
    }

    async fn revoke_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &RevokeMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        tombstone_expires_at: DateTime<Utc>,
    ) -> Result<RevokeDbCommit, AppError> {
        self.0
            .revoke_message_tx(actor_user_id, input, window, now, tombstone_expires_at)
            .await
    }
}

#[derive(Debug, Clone)]
struct SharedFanoutStore(Arc<InMemoryGroupFanoutStore>);

#[async_trait]
impl GroupFanoutStore for SharedFanoutStore {
    async fn fetch_member_ids(&self, conversation_id: Uuid) -> Result<Vec<Uuid>, AppError> {
        self.0.fetch_member_ids(conversation_id).await
    }

    async fn advance_sender_read_cursor(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Result<(), AppError> {
        self.0
            .advance_sender_read_cursor(conversation_id, sender_id, timeline_epoch, seq_id)
            .await
    }
}

struct TestHarness {
    dispatcher: GatewayWsDispatcher<
        MockSeqStore,
        MockWatermarkStore,
        SharedTombstoneStore,
        SharedFanoutStore,
    >,
    hub: Arc<WsHub>,
    conversations: Arc<InMemoryConversationsRepository>,
    media: Arc<InMemoryMediaRepository>,
    blocks: Arc<InMemoryBlocksRepository>,
    tombstones: Arc<InMemoryTombstoneStore>,
    fanout_store: Arc<InMemoryGroupFanoutStore>,
    clock: Arc<FixedClock>,
}

#[derive(Debug, Default)]
struct NoopPushTransport;

#[async_trait]
impl PushHttpTransport for NoopPushTransport {
    async fn send(&self, _request: &PushTransportRequest) -> Result<(), AppError> {
        Ok(())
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

fn build_harness() -> TestHarness {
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
        blocks,
        tombstones,
        fanout_store,
        clock,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_dispatcher(
    hub: &Arc<WsHub>,
    broker: &Arc<InProcessBroker>,
    conversations: &Arc<InMemoryConversationsRepository>,
    media: &Arc<InMemoryMediaRepository>,
    blocks: &Arc<InMemoryBlocksRepository>,
    rate_limiter: Arc<RateLimitState>,
    seq_allocator: Arc<SeqAllocator<MockSeqStore>>,
    tombstones: &Arc<InMemoryTombstoneStore>,
    fanout_store: &Arc<InMemoryGroupFanoutStore>,
    call_signaling: Arc<CallSignalingManager>,
    clock_dyn: Arc<dyn chat_common::clock::Clock>,
) -> GatewayWsDispatcher<MockSeqStore, MockWatermarkStore, SharedTombstoneStore, SharedFanoutStore>
{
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
        clock: clock_dyn,
    })
}

fn make_session(user_id: Uuid) -> AuthenticatedSession {
    AuthenticatedSession {
        conn_id: Uuid::now_v7(),
        user_id,
        device_id: Uuid::now_v7(),
        session_ver: 1,
        supports_zstd: false,
        protocol_version: 1,
        platform: proto::Platform::Linux,
        app_version: "0.1.0".to_owned(),
    }
}

async fn setup_direct_room(h: &TestHarness) -> (Uuid, Uuid, Uuid) {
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

fn register_hub_session(
    hub: &WsHub,
    sess: &AuthenticatedSession,
) -> crate::ws::ConnectionRegistration {
    hub.register_connection(RegisteredSessionInfo {
        conn_id: sess.conn_id,
        user_id: sess.user_id,
        device_id: sess.device_id,
        session_ver: 1,
        supports_zstd: false,
    })
}

fn text_send_payload(conv_id: Uuid, client_msg_id: Uuid, body: &str) -> proto::WirePayload {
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

#[tokio::test]
async fn dispatch_handles_ping_and_presence_hooks() {
    // Arrange
    let h = build_harness();
    let alice_sess = make_session(Uuid::now_v7());
    let bob_sess = make_session(Uuid::now_v7());

    // Act
    h.dispatcher.on_connected(&alice_sess).await;
    h.dispatcher.on_connected(&bob_sess).await;
    let pong = h
        .dispatcher
        .dispatch(
            &alice_sess,
            1,
            proto::WirePayload {
                body: Some(wire_payload::Body::Ping(proto::Ping { seq: 9 })),
            },
        )
        .await
        .unwrap()
        .unwrap();

    // Assert
    assert_eq!(h.dispatcher.online_user_count(), 2);
    assert!(matches!(
        pong.body,
        Some(wire_payload::Body::Pong(proto::Pong { seq: 9, .. }))
    ));
    h.dispatcher.on_disconnected(&alice_sess).await;
    h.dispatcher.on_disconnected(&bob_sess).await;
    assert_eq!(h.dispatcher.online_user_count(), 0);
}

#[tokio::test]
async fn dispatch_handles_send_idempotency_and_fanout() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);
    h.dispatcher.on_connected(&alice_sess).await;
    h.dispatcher.on_connected(&bob_sess).await;

    // Act
    let payload = text_send_payload(conv_id, Uuid::now_v7(), "hello bob");
    let ack = h
        .dispatcher
        .dispatch(&alice_sess, 2, payload.clone())
        .await
        .unwrap()
        .unwrap();
    let delivered = bob_reg.receiver.recv().await.expect("bob MessageDeliver");
    let dup_ack = h
        .dispatcher
        .dispatch(&alice_sess, 3, payload)
        .await
        .unwrap()
        .unwrap();

    // Assert
    assert!(matches!(
        ack.body,
        Some(wire_payload::Body::SendMessageAck(ref a)) if a.seq_id == 1 && !a.is_duplicate
    ));
    assert!(matches!(
        codec::decode_envelope(&delivered.bytes)
            .unwrap()
            .payload
            .body,
        Some(wire_payload::Body::MessageDeliver(_))
    ));
    assert!(matches!(
        dup_ack.body,
        Some(wire_payload::Body::SendMessageAck(ref a)) if a.seq_id == 1 && a.is_duplicate
    ));
}

#[tokio::test]
async fn dispatch_handles_typing_and_blocks_enforcement() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);

    // Act
    h.dispatcher
        .dispatch(
            &alice_sess,
            4,
            proto::WirePayload {
                body: Some(wire_payload::Body::TypingIndicator(
                    proto::TypingIndicator {
                        conversation_id: conv_id.to_string(),
                        user_id: String::new(),
                        is_typing: true,
                    },
                )),
            },
        )
        .await
        .unwrap();
    let typing = bob_reg.receiver.recv().await.expect("bob TypingIndicator");
    h.blocks
        .block_user(alice, bob, h.clock.now_utc())
        .await
        .unwrap();
    let blocked = h
        .dispatcher
        .dispatch(
            &bob_sess,
            5,
            text_send_payload(conv_id, Uuid::now_v7(), "x"),
        )
        .await;

    // Assert
    assert!(matches!(
        codec::decode_envelope(&typing.bytes).unwrap().payload.body,
        Some(wire_payload::Body::TypingIndicator(ref t)) if t.is_typing
    ));
    assert!(matches!(blocked, Err(AppError::Forbidden)));
}

async fn seed_tombstone_msg(h: &TestHarness, conv_id: Uuid, sender: Uuid, msg_id: Uuid) {
    h.tombstones.insert_member(conv_id, sender, "OWNER").await;
    h.tombstones
        .insert_message(InMemoryMessageRecord {
            conversation_id: conv_id,
            timeline_epoch: 1,
            seq_id: 1,
            created_at: h.clock.now_utc(),
            server_msg_id: msg_id,
            sender_id: sender,
            msg_type: MessageKind::Text,
            body_text: Some("orig".to_owned()),
            media_id: None,
            media_object_key: None,
            media_thumbnail_object_key: None,
            edited_at: None,
            revoked_at: None,
        })
        .await;
}

#[tokio::test]
async fn dispatch_handles_edit_and_revoke_tombstones() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let now_ms = h.clock.now_utc().timestamp_millis();
    let msg_id = Uuid::now_v7();
    seed_tombstone_msg(&h, conv_id, alice, msg_id).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);

    // Act
    let edit_req = proto::WirePayload {
        body: Some(wire_payload::Body::EditMessageRequest(
            proto::EditMessageRequest {
                conversation_id: conv_id.to_string(),
                server_msg_id: msg_id.to_string(),
                original_created_at_ms: now_ms,
                new_body_text: "edited".to_owned(),
                timeline_epoch: 1,
                seq_id: 1,
            },
        )),
    };
    let edit_ack = h
        .dispatcher
        .dispatch(&alice_sess, 10, edit_req)
        .await
        .unwrap()
        .unwrap();
    let _ = bob_reg.receiver.recv().await.expect("MessageEditedEvent");

    let rev_req = proto::WirePayload {
        body: Some(wire_payload::Body::RevokeMessageRequest(
            proto::RevokeMessageRequest {
                conversation_id: conv_id.to_string(),
                server_msg_id: msg_id.to_string(),
                original_created_at_ms: now_ms,
                timeline_epoch: 1,
                seq_id: 1,
            },
        )),
    };
    let rev_ack = h
        .dispatcher
        .dispatch(&alice_sess, 11, rev_req)
        .await
        .unwrap()
        .unwrap();
    let _ = bob_reg.receiver.recv().await.expect("MessageRevokedEvent");

    // Assert
    assert!(matches!(
        edit_ack.body,
        Some(wire_payload::Body::EditMessageAck(_))
    ));
    assert!(matches!(
        rev_ack.body,
        Some(wire_payload::Body::RevokeMessageAck(_))
    ));
}

#[tokio::test]
async fn dispatch_handles_p2p_call_signaling_lifecycle() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);
    let call_id = Uuid::now_v7().to_string();

    // Act
    let invite = proto::WirePayload {
        body: Some(wire_payload::Body::CallInvite(proto::CallInvite {
            call_id: call_id.clone(),
            conversation_id: conv_id.to_string(),
            media_kind: proto::CallMediaKind::Video as i32,
            sdp_offer: "v=0".to_owned(),
            ..proto::CallInvite::default()
        })),
    };
    h.dispatcher
        .dispatch(&alice_sess, 12, invite)
        .await
        .unwrap();
    let inv_frame = bob_reg.receiver.recv().await.expect("bob CallInvite");

    let ice = proto::WirePayload {
        body: Some(wire_payload::Body::CallIceCandidate(
            proto::CallIceCandidate {
                call_id: call_id.clone(),
                candidate: "candidate:1".to_owned(),
                sdp_mid: "0".to_owned(),
                sdp_mline_index: 0,
            },
        )),
    };
    h.dispatcher.dispatch(&alice_sess, 13, ice).await.unwrap();
    let _ = bob_reg.receiver.recv().await.expect("bob CallIceCandidate");

    let hangup = proto::WirePayload {
        body: Some(wire_payload::Body::CallHangup(proto::CallHangup {
            call_id: call_id.clone(),
            reason: "NORMAL".to_owned(),
        })),
    };
    h.dispatcher
        .dispatch(&alice_sess, 14, hangup.clone())
        .await
        .unwrap();
    let _ = bob_reg.receiver.recv().await.expect("bob CallHangup");

    // Assert
    assert!(matches!(
        codec::decode_envelope(&inv_frame.bytes)
            .unwrap()
            .payload
            .body,
        Some(wire_payload::Body::CallInvite(_))
    ));
    let after_end = h.dispatcher.dispatch(&bob_sess, 15, hangup).await;
    assert!(matches!(after_end, Err(AppError::NotFound)));
}

#[tokio::test]
async fn on_connected_replays_ringing_call_invite_for_offline_and_second_callee_device() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let call_id = Uuid::now_v7().to_string();
    let offer_sdp = "v=0\r\no=- 77 1 IN IP4 127.0.0.1\r\ns=wake-offer";

    let invite = proto::WirePayload {
        body: Some(wire_payload::Body::CallInvite(proto::CallInvite {
            call_id: call_id.clone(),
            conversation_id: conv_id.to_string(),
            media_kind: proto::CallMediaKind::Audio as i32,
            sdp_offer: offer_sdp.to_owned(),
            ..proto::CallInvite::default()
        })),
    };
    h.dispatcher
        .dispatch(&alice_sess, 21, invite)
        .await
        .unwrap();

    // Act: Bob device 1 wakes up from offline and connects, then Bob device 2 also connects while ringing.
    let bob_dev1 = make_session(bob);
    let mut bob_reg1 = register_hub_session(&h.hub, &bob_dev1);
    h.dispatcher.on_connected(&bob_dev1).await;

    let bob_dev2 = make_session(bob);
    let mut bob_reg2 = register_hub_session(&h.hub, &bob_dev2);
    h.dispatcher.on_connected(&bob_dev2).await;

    // Assert: both newly connected callee devices receive the replayed CallInvite with exact SDP.
    for rx in [&mut bob_reg1.receiver, &mut bob_reg2.receiver] {
        let frame = rx.try_recv().expect("replayed CallInvite on connect");
        let decoded = codec::decode_envelope(&frame.bytes).unwrap();
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::CallInvite(ref inv))
                if inv.call_id == call_id && inv.sdp_offer == offer_sdp
        ));
    }
}

fn media_send_payload(conv_id: Uuid, client_msg_id: Uuid, media_id: Uuid) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest {
                conversation_id: conv_id.to_string(),
                client_msg_id: client_msg_id.to_string(),
                msg_type: proto::MessageType::Media as i32,
                media_id: media_id.to_string(),
                ..proto::SendMessageRequest::default()
            },
        )),
    }
}

async fn seed_media_object(
    h: &TestHarness,
    uploader_id: Uuid,
    conversation_id: Option<Uuid>,
    usage_scope: MediaUsageScope,
    ready: bool,
) -> Uuid {
    let media_id = Uuid::now_v7();
    let now = h.clock.now_utc();
    h.media
        .insert_media_object(&NewMediaObject {
            id: media_id,
            usage_scope,
            conversation_id,
            uploader_id,
            storage_backend: StorageBackendKind::LocalFs,
            object_key: format!("msg/2026-11-22/{media_id}"),
            thumbnail_object_key: Some(format!("msg/2026-11-22/{media_id}_thumb.webp")),
            file_name: "contract.png".to_owned(),
            declared_size_bytes: 12_345,
            sha256_hex: "a".repeat(64),
            media_kind: MediaKindDto::Image,
            width: Some(1280),
            height: Some(720),
            expires_at: Some(now + chrono::Duration::days(14)),
            created_at: now,
        })
        .await
        .unwrap();
    if ready {
        h.media
            .mark_ready(media_id, "image/png", 12_000, now)
            .await
            .unwrap();
    }
    media_id
}

#[tokio::test]
async fn send_media_rejects_missing_unowned_cross_room_avatar_and_uploading_objects() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let missing_id = Uuid::now_v7();
    let uploading_id =
        seed_media_object(&h, alice, Some(conv_id), MediaUsageScope::Message, false).await;
    let other_uploader_id =
        seed_media_object(&h, bob, Some(conv_id), MediaUsageScope::Message, true).await;
    let other_room_id = seed_media_object(
        &h,
        alice,
        Some(Uuid::now_v7()),
        MediaUsageScope::Message,
        true,
    )
    .await;
    let avatar_id = seed_media_object(&h, alice, None, MediaUsageScope::Avatar, true).await;

    // Act & Assert: negative security cases (HRK-G3-01)
    let missing = h
        .dispatcher
        .dispatch(
            &alice_sess,
            20,
            media_send_payload(conv_id, Uuid::now_v7(), missing_id),
        )
        .await;
    assert!(matches!(missing, Err(AppError::NotFound)));

    let uploading = h
        .dispatcher
        .dispatch(
            &alice_sess,
            21,
            media_send_payload(conv_id, Uuid::now_v7(), uploading_id),
        )
        .await;
    assert!(matches!(
        uploading,
        Err(AppError::Conflict { ref message }) if message == "media upload is not completed"
    ));

    for (corr, bad_id) in [
        (22, other_uploader_id),
        (23, other_room_id),
        (24, avatar_id),
    ] {
        let res = h
            .dispatcher
            .dispatch(
                &alice_sess,
                corr,
                media_send_payload(conv_id, Uuid::now_v7(), bad_id),
            )
            .await;
        assert!(matches!(res, Err(AppError::Forbidden)));
    }
}

#[tokio::test]
async fn send_media_populates_complete_media_metadata_on_live_fanout() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);
    h.dispatcher.on_connected(&alice_sess).await;
    h.dispatcher.on_connected(&bob_sess).await;
    let valid_id =
        seed_media_object(&h, alice, Some(conv_id), MediaUsageScope::Message, true).await;

    // Act
    let ack = h
        .dispatcher
        .dispatch(
            &alice_sess,
            25,
            media_send_payload(conv_id, Uuid::now_v7(), valid_id),
        )
        .await
        .unwrap()
        .unwrap();
    let delivered = bob_reg.receiver.recv().await.expect("bob media deliver");

    // Assert
    assert!(matches!(
        ack.body,
        Some(wire_payload::Body::SendMessageAck(ref a)) if a.seq_id == 1
    ));
    let decoded = codec::decode_envelope(&delivered.bytes).unwrap();
    let deliver = match decoded.payload.body {
        Some(wire_payload::Body::MessageDeliver(d)) => Some(d),
        _ => None,
    }
    .expect("expected MessageDeliver");
    let meta = deliver.message.unwrap().media.unwrap();
    assert_eq!(meta.media_id, valid_id.to_string());
    assert_eq!(meta.file_name, "contract.png");
    assert_eq!(meta.mime_type, "image/png");
    assert_eq!(meta.size_bytes, 12_000);
    assert_eq!(meta.width, 1280);
    assert_eq!(meta.height, 720);
    assert!(meta.has_thumbnail);
}

#[tokio::test]
async fn dispatch_rejects_server_only_call_and_sfu_frames() {
    // Arrange
    let h = build_harness();
    let alice = make_session(Uuid::now_v7());

    // Act & Assert: every server-originated frame sent by a client is rejected cleanly
    let server_only_frames = [
        wire_payload::Body::CallUpgradeToSfu(proto::CallUpgradeToSfu {
            call_id: "c-sfu".to_owned(),
            ..proto::CallUpgradeToSfu::default()
        }),
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse::default()),
        wire_payload::Body::SfuEvent(proto::SfuEvent::default()),
        wire_payload::Body::ReconnectMedia(proto::ReconnectMedia::default()),
        wire_payload::Body::CallAnsweredElsewhere(proto::CallAnsweredElsewhere {
            call_id: "c-ans".to_owned(),
            winning_device_id: Uuid::now_v7().to_string(),
        }),
        wire_payload::Body::CallBusy(proto::CallBusy {
            call_id: "c-busy".to_owned(),
        }),
        wire_payload::Body::CallTimeout(proto::CallTimeout {
            call_id: "c-to".to_owned(),
        }),
    ];
    for (idx, body) in server_only_frames.into_iter().enumerate() {
        let err = h
            .dispatcher
            .dispatch(
                &alice,
                40 + idx as u64,
                proto::WirePayload { body: Some(body) },
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::InvalidInput { ref message } if message.contains("server-originated")),
            "expected server-originated rejection, got: {err:?}"
        );
    }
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

type TestDispatcher =
    GatewayWsDispatcher<MockSeqStore, MockWatermarkStore, SharedTombstoneStore, SharedFanoutStore>;

async fn build_sfu_dispatch_harness() -> (Arc<WsHub>, TestDispatcher, Uuid, Uuid, Uuid, Uuid) {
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

async fn establish_p2p_call(
    dispatcher: &TestDispatcher,
    alice_sess: &AuthenticatedSession,
    bob_sess: &AuthenticatedSession,
    alice_reg: &mut crate::ws::ConnectionRegistration,
    bob_reg: &mut crate::ws::ConnectionRegistration,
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
    let _ = bob_reg.receiver.recv().await.unwrap();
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
    let _ = alice_reg.receiver.recv().await.unwrap();
    call_id
}

async fn upgrade_third_party_to_sfu(
    dispatcher: &TestDispatcher,
    alice_sess: &AuthenticatedSession,
    charlie_sess: &AuthenticatedSession,
    alice_reg: &mut crate::ws::ConnectionRegistration,
    charlie_reg: &mut crate::ws::ConnectionRegistration,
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

#[tokio::test]
async fn dispatch_routes_call_invite_third_party_and_sfu_control_request() {
    // Arrange
    let (hub, dispatcher, conv_id, alice, bob, charlie) = build_sfu_dispatch_harness().await;
    let (alice_sess, bob_sess, charlie_sess) = (
        make_session(alice),
        make_session(bob),
        make_session(charlie),
    );
    let mut alice_reg = register_hub_session(&hub, &alice_sess);
    let mut bob_reg = register_hub_session(&hub, &bob_sess);
    let mut charlie_reg = register_hub_session(&hub, &charlie_sess);

    // Act 1 & 2: establish P2P call, invite third party, upgrade to SFU
    let call_id = establish_p2p_call(
        &dispatcher,
        &alice_sess,
        &bob_sess,
        &mut alice_reg,
        &mut bob_reg,
        conv_id,
    )
    .await;
    let upgrade = upgrade_third_party_to_sfu(
        &dispatcher,
        &alice_sess,
        &charlie_sess,
        &mut alice_reg,
        &mut charlie_reg,
        call_id,
        charlie,
    )
    .await;
    assert_eq!(
        upgrade.sfu_signaling_endpoint,
        "wss://chat.example.com/v1/ws"
    );

    // Act 3: unlock SfuControlRequest (64) JOIN -> returns SfuControlResponse (65)
    let params = serde_json::to_vec(&serde_json::json!({
        "call_join_token": upgrade.call_join_token
    }))
    .unwrap();
    let join_ack = dispatcher
        .dispatch(
            &alice_sess,
            5,
            proto::WirePayload {
                body: Some(wire_payload::Body::SfuControlRequest(
                    proto::SfuControlRequest {
                        room_id: upgrade.room_id.clone(),
                        action: "JOIN".to_owned(),
                        call_join_token: upgrade.call_join_token,
                        json_params: params,
                    },
                )),
            },
        )
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        join_ack.body,
        Some(wire_payload::Body::SfuControlResponse(ref r)) if r.room_id == upgrade.room_id && r.action == "JOIN"
    ));
}

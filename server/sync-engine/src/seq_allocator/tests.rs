use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::MAX_TEXT_BYTES;
use chat_common::error::AppError;
use chat_proto::v1 as proto;

use super::{
    AllocateMessageInput, AllocatedMessage, IdempotencyRecord, MessageKind, SQL_INSERT_IDEMPOTENCY,
    SQL_INSERT_MESSAGE, SQL_LOCK_CONVERSATION, SQL_LOOKUP_IDEMPOTENCY, SeqAllocator, SeqStore,
};

#[derive(Debug)]
struct MockConvState {
    head_seq_id: i64,
    timeline_epoch: i32,
}

#[derive(Debug, Clone)]
struct StoredPartitionRow {
    server_msg_id: Uuid,
    seq_id: i64,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Default)]
struct InMemorySeqState {
    conversations: HashMap<Uuid, MockConvState>,
    /// Unpartitioned global lookup table `(conversation_id, sender_id, client_msg_id)`.
    idempotency: HashMap<(Uuid, Uuid, Uuid), IdempotencyRecord>,
    /// Daily partitioned `messages_YYYY_MM_DD` buckets keyed by UTC date.
    daily_partitions: BTreeMap<NaiveDate, Vec<StoredPartitionRow>>,
}

#[derive(Debug)]
struct InMemorySeqStore {
    state: Mutex<InMemorySeqState>,
    fast_path_hits: AtomicUsize,
    lock_acquisitions: AtomicUsize,
    double_check_hits: AtomicUsize,
    /// Test hook: when true, Step 1 intentionally returns `None` to simulate two concurrent
    /// retries slipping past the lock-free fast-path at the exact same instant.
    bypass_fast_path_once: AtomicBool,
}

impl InMemorySeqStore {
    fn with_conversation(conv_id: Uuid, head_seq_id: i64, timeline_epoch: i32) -> Self {
        let mut state = InMemorySeqState::default();
        state.conversations.insert(
            conv_id,
            MockConvState {
                head_seq_id,
                timeline_epoch,
            },
        );
        Self {
            state: Mutex::new(state),
            fast_path_hits: AtomicUsize::new(0),
            lock_acquisitions: AtomicUsize::new(0),
            double_check_hits: AtomicUsize::new(0),
            bypass_fast_path_once: AtomicBool::new(false),
        }
    }

    fn persist_row(
        guard: &mut InMemorySeqState,
        input: &AllocateMessageInput,
        server_msg_id: Uuid,
        timeline_epoch: i32,
        next_seq: i64,
        now: DateTime<Utc>,
    ) {
        if let Some(conv_mut) = guard.conversations.get_mut(&input.conversation_id) {
            conv_mut.head_seq_id = next_seq;
        }
        let record = IdempotencyRecord {
            conversation_id: input.conversation_id,
            sender_id: input.sender_id,
            client_msg_id: input.client_msg_id,
            server_msg_id,
            timeline_epoch,
            seq_id: next_seq,
            msg_created_at: now,
        };
        guard.idempotency.insert(
            (input.conversation_id, input.sender_id, input.client_msg_id),
            record,
        );
        guard
            .daily_partitions
            .entry(now.date_naive())
            .or_default()
            .push(StoredPartitionRow {
                server_msg_id,
                seq_id: next_seq,
                created_at: now,
            });
    }
}

#[async_trait]
impl SeqStore for Arc<InMemorySeqStore> {
    async fn lookup_idempotency(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        client_msg_id: Uuid,
    ) -> Result<Option<IdempotencyRecord>, AppError> {
        if self.bypass_fast_path_once.swap(false, Ordering::SeqCst) {
            return Ok(None);
        }
        let guard = self.state.lock().await;
        let hit = guard
            .idempotency
            .get(&(conversation_id, sender_id, client_msg_id))
            .cloned();
        if hit.is_some() {
            self.fast_path_hits.fetch_add(1, Ordering::SeqCst);
        }
        Ok(hit)
    }

    async fn allocate_under_lock(
        &self,
        input: &AllocateMessageInput,
        server_msg_id: Uuid,
        now: DateTime<Utc>,
        _idempotency_expires_at: DateTime<Utc>,
    ) -> Result<AllocatedMessage, AppError> {
        let mut guard = self.state.lock().await;
        self.lock_acquisitions.fetch_add(1, Ordering::SeqCst);

        let Some(conv) = guard.conversations.get(&input.conversation_id) else {
            return Err(AppError::NotFound);
        };
        let current_head = conv.head_seq_id;
        let timeline_epoch = conv.timeline_epoch;

        // Step 3: Double-check inside per-room lock.
        if let Some(existing) = guard
            .idempotency
            .get(&(input.conversation_id, input.sender_id, input.client_msg_id))
            .cloned()
        {
            self.double_check_hits.fetch_add(1, Ordering::SeqCst);
            return AllocatedMessage::from_idempotency(&existing);
        }

        // Step 4: Increment `head_seq_id` and write atomically to idempotency + daily partition.
        let next_seq = current_head + 1;
        InMemorySeqStore::persist_row(
            &mut guard,
            input,
            server_msg_id,
            timeline_epoch,
            next_seq,
            now,
        );

        Ok(AllocatedMessage {
            conversation_id: input.conversation_id,
            client_msg_id: input.client_msg_id,
            server_msg_id,
            timeline_epoch: u32::try_from(timeline_epoch).unwrap(),
            seq_id: u64::try_from(next_seq).unwrap(),
            created_at: now,
            is_duplicate: false,
        })
    }
}

fn text_input(conv_id: Uuid, sender_id: Uuid, client_msg_id: Uuid) -> AllocateMessageInput {
    AllocateMessageInput {
        conversation_id: conv_id,
        sender_id,
        client_msg_id,
        msg_type: MessageKind::Text,
        body_text: Some("hello midnight".to_owned()),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
    }
}

#[tokio::test]
async fn seq_allocator_deduplicates_retry_across_utc_midnight_partition_boundary() {
    // Arrange: send 50ms before 00:00:00 UTC on 2026-11-21
    let conv_id = Uuid::now_v7();
    let sender_id = Uuid::now_v7();
    let client_msg_id = Uuid::now_v7();
    let before_midnight = Utc.with_ymd_and_hms(2026, 11, 21, 23, 59, 59).unwrap()
        + chrono::Duration::milliseconds(950);
    let after_midnight =
        Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap() + chrono::Duration::milliseconds(200);

    let clock = Arc::new(FixedClock::new(before_midnight));
    let store = Arc::new(InMemorySeqStore::with_conversation(conv_id, 0, 1));
    let allocator = SeqAllocator::new(Arc::clone(&store), Arc::clone(&clock) as Arc<_>);
    let input = text_input(conv_id, sender_id, client_msg_id);

    // Act: initial write on 2026-11-21, then retry after crossing 00:00 UTC into 2026-11-22
    let first = allocator.allocate_message(&input).await.unwrap();
    clock.set(after_midnight);
    let retry = allocator.allocate_message(&input).await.unwrap();

    // Assert: zero duplicate row, zero extra seq_id, fast-path served without FOR UPDATE lock
    assert!(!first.is_duplicate);
    assert!(retry.is_duplicate);
    assert_eq!(retry.server_msg_id, first.server_msg_id);
    assert_eq!(retry.seq_id, 1);
    assert_eq!(retry.timeline_epoch, 1);
    assert_eq!(retry.created_at, before_midnight);
    assert_eq!(store.fast_path_hits.load(Ordering::SeqCst), 1);
    assert_eq!(store.lock_acquisitions.load(Ordering::SeqCst), 1);

    let guard = store.state.lock().await;
    assert_eq!(guard.conversations.get(&conv_id).unwrap().head_seq_id, 1);
    let day1_rows = guard
        .daily_partitions
        .get(&NaiveDate::from_ymd_opt(2026, 11, 21).unwrap())
        .unwrap();
    assert_eq!(day1_rows.len(), 1);
    assert_eq!(day1_rows[0].server_msg_id, first.server_msg_id);
    assert_eq!(day1_rows[0].seq_id, 1);
    assert_eq!(day1_rows[0].created_at, before_midnight);
    assert!(
        !guard
            .daily_partitions
            .contains_key(&NaiveDate::from_ymd_opt(2026, 11, 22).unwrap())
    );
}

#[tokio::test]
async fn seq_allocator_double_check_inside_lock_prevents_concurrent_retry_seq_gap() {
    // Arrange: simulate two concurrent retries both missing fast-path Step 1
    let conv_id = Uuid::now_v7();
    let sender_id = Uuid::now_v7();
    let client_msg_id = Uuid::now_v7();
    let now = Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 1).unwrap();
    let clock = Arc::new(FixedClock::new(now));
    let store = Arc::new(InMemorySeqStore::with_conversation(conv_id, 10, 2));
    let allocator = SeqAllocator::new(Arc::clone(&store), clock);

    let first_input = text_input(conv_id, sender_id, client_msg_id);
    let first = allocator.allocate_message(&first_input).await.unwrap();

    // Act: force Step 1 miss so retry enters Step 2 (`FOR UPDATE`) and hits Step 3 double-check
    store.bypass_fast_path_once.store(true, Ordering::SeqCst);
    let raced_retry = allocator.allocate_message(&first_input).await.unwrap();
    let next_msg = allocator
        .allocate_message(&text_input(conv_id, sender_id, Uuid::now_v7()))
        .await
        .unwrap();

    // Assert: zero duplicate, zero seq_id gap (`11` -> `12`)
    assert_eq!(first.seq_id, 11);
    assert!(raced_retry.is_duplicate);
    assert_eq!(raced_retry.seq_id, 11);
    assert_eq!(raced_retry.server_msg_id, first.server_msg_id);
    assert_eq!(store.double_check_hits.load(Ordering::SeqCst), 1);
    assert!(!next_msg.is_duplicate);
    assert_eq!(next_msg.seq_id, 12);
    assert_eq!(next_msg.timeline_epoch, 2);
}

#[tokio::test]
async fn seq_allocator_rejects_oversized_body_before_touching_store() {
    // Arrange
    let conv_id = Uuid::now_v7();
    let sender_id = Uuid::now_v7();
    let store = Arc::new(InMemorySeqStore::with_conversation(conv_id, 0, 1));
    let allocator = SeqAllocator::new(
        Arc::clone(&store),
        Arc::new(FixedClock::new(
            Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap(),
        )),
    );
    let oversized = AllocateMessageInput {
        conversation_id: conv_id,
        sender_id,
        client_msg_id: Uuid::now_v7(),
        msg_type: MessageKind::Text,
        body_text: Some("a".repeat((MAX_TEXT_BYTES as usize) + 1)),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
    };

    // Act
    let err = allocator.allocate_message(&oversized).await.unwrap_err();

    // Assert
    assert!(matches!(err, AppError::PayloadTooLarge { .. }));
    assert_eq!(store.lock_acquisitions.load(Ordering::SeqCst), 0);
}

#[test]
fn proto_conversion_and_parameterized_sql_invariants_hold() {
    // Arrange
    let sender_id = Uuid::now_v7();
    let conv_id = Uuid::now_v7();
    let client_msg_id = Uuid::now_v7();
    let req = proto::SendMessageRequest {
        conversation_id: conv_id.to_string(),
        client_msg_id: client_msg_id.to_string(),
        msg_type: proto::MessageType::Text as i32,
        body_text: "xin chao".to_owned(),
        media_id: String::new(),
        reply_to_msg_id: String::new(),
        e2ee_ciphertext: Vec::new(),
    };

    // Act
    let parsed = AllocateMessageInput::from_proto(sender_id, &req).unwrap();

    // Assert
    assert_eq!(parsed.conversation_id, conv_id);
    assert_eq!(parsed.client_msg_id, client_msg_id);
    assert!(SQL_LOCK_CONVERSATION.contains("FOR UPDATE"));
    assert!(SQL_LOOKUP_IDEMPOTENCY.contains("message_idempotency"));
    assert!(SQL_INSERT_IDEMPOTENCY.contains("$8"));
    assert!(SQL_INSERT_MESSAGE.contains("$12::JSONB"));
}

//! `MessageBroker` trait and bounded `InProcessBroker` implementation (`WP-01`, `ADR-001`).
//!
//! Abstracts real-time fanout and revocation delivery so GĐ1–GĐ3 runs in-process with zero
//! external broker RAM overhead while GĐ4 can swap in a NATS `JetStream` adapter behind the same
//! trait boundary without changing domain logic.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use chat_common::clock::{Clock, SystemClock};
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tracing::{debug, warn};
use uuid::Uuid;

/// Default bounded per-topic broadcast ring capacity.
pub const DEFAULT_TOPIC_CAPACITY: usize = 256;
/// Minimum allowed per-topic bounded capacity.
pub const MIN_TOPIC_CAPACITY: usize = 16;
/// Maximum allowed per-topic bounded capacity to cap per-topic RAM on VPS 2 GB.
pub const MAX_TOPIC_CAPACITY: usize = 4_096;

/// Routing subject for broker publish/subscribe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrokerTopic {
    /// Conversation-scoped delivery (messages, edits, revokes, read receipts, typing).
    Conversation(Uuid),
    /// User-scoped delivery (self multi-device sync, block updates, discovered rooms).
    User(Uuid),
    /// Cluster-wide session revocation bus (`FORCE_LOGOUT` <= 3s, `ADR-004`).
    SessionRevocations,
}

/// Immediate session revocation signal propagated over [`BrokerTopic::SessionRevocations`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRevokedSignal {
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub revoked_session_ver: u32,
    pub reason: String,
}

/// Typed domain event carried over [`MessageBroker`].
///
/// Note: callers MUST NOT emit message body contents into structured logs (Zero-PII policy).
#[derive(Debug, Clone, PartialEq)]
pub enum BrokerEvent {
    /// Newly committed message ready for fanout & multi-device echo (published strictly post-COMMIT).
    MessageDelivered(Box<proto::MessageItem>),
    /// Message edit committed and ready for online fanout.
    MessageEdited(proto::MessageEditedEvent),
    /// Message revocation tombstone committed and ready for online fanout.
    MessageRevoked(proto::MessageRevokedEvent),
    /// Read receipt progress broadcast.
    ReadReceipt(proto::ReadReceiptBroadcast),
    /// Group or direct conversation membership/metadata mutation.
    ConversationUpdated(proto::ConversationEvent),
    /// User block/unblock state synchronization across the blocker's devices.
    UserBlockSynced(proto::UserBlockSyncEvent),
    /// Ephemeral typing indicator (lowest priority; droppable under backpressure).
    Typing(proto::TypingIndicator),
    /// Immediate device/session revocation trigger for `FORCE_LOGOUT`.
    SessionRevoked(SessionRevokedSignal),
}

impl BrokerEvent {
    /// Low-cardinality event kind tag safe for metrics and Zero-PII structured logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::MessageDelivered(_) => "message_delivered",
            Self::MessageEdited(_) => "message_edited",
            Self::MessageRevoked(_) => "message_revoked",
            Self::ReadReceipt(_) => "read_receipt",
            Self::ConversationUpdated(_) => "conversation_updated",
            Self::UserBlockSynced(_) => "user_block_synced",
            Self::Typing(_) => "typing",
            Self::SessionRevoked(_) => "session_revoked",
        }
    }
}

/// Enveloped event published onto a [`BrokerTopic`].
#[derive(Debug, Clone, PartialEq)]
pub struct BrokerMessage {
    pub topic: BrokerTopic,
    pub event: BrokerEvent,
    pub published_at_ms: i64,
}

/// Errors surfaced when receiving from a [`BrokerSubscription`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrokerRecvError {
    /// Consumer fell behind the bounded ring buffer and missed `skipped` messages.
    /// Callers should trigger watermark delta catch-up or drop slow connections.
    Lagged { skipped: u64 },
    /// Underlying broker channel closed.
    Closed,
}

/// Bounded subscription handle returned by [`MessageBroker::subscribe`].
pub struct BrokerSubscription {
    topic: BrokerTopic,
    receiver: broadcast::Receiver<BrokerMessage>,
}

impl fmt::Debug for BrokerSubscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrokerSubscription")
            .field("topic", &self.topic)
            .finish_non_exhaustive()
    }
}

impl BrokerSubscription {
    /// Topic this subscription listens to.
    #[must_use]
    pub const fn topic(&self) -> BrokerTopic {
        self.topic
    }

    /// Awaits the next [`BrokerMessage`] on this bounded subscription.
    pub async fn recv(&mut self) -> Result<BrokerMessage, BrokerRecvError> {
        match self.receiver.recv().await {
            Ok(msg) => Ok(msg),
            Err(RecvError::Lagged(skipped)) => Err(BrokerRecvError::Lagged { skipped }),
            Err(RecvError::Closed) => Err(BrokerRecvError::Closed),
        }
    }

    /// Attempts to receive a queued message without awaiting.
    pub fn try_recv(&mut self) -> Result<Option<BrokerMessage>, BrokerRecvError> {
        match self.receiver.try_recv() {
            Ok(msg) => Ok(Some(msg)),
            Err(broadcast::error::TryRecvError::Empty) => Ok(None),
            Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                Err(BrokerRecvError::Lagged { skipped })
            }
            Err(broadcast::error::TryRecvError::Closed) => Err(BrokerRecvError::Closed),
        }
    }
}

/// Asynchronous pub/sub abstraction for chat fanout and session revocation (`ADR-001`).
#[async_trait]
pub trait MessageBroker: Send + Sync + fmt::Debug {
    /// Publishes an event to `topic`. Returns the number of active subscribers notified.
    ///
    /// Publishing to a topic with zero active subscribers succeeds with `Ok(0)` because
    /// offline recipients recover via watermark sync and push notifications.
    async fn publish(&self, topic: BrokerTopic, event: BrokerEvent) -> Result<usize, AppError>;

    /// Subscribes to `topic` with a bounded delivery ring.
    async fn subscribe(&self, topic: BrokerTopic) -> Result<BrokerSubscription, AppError>;
}

/// Bounded in-process pub/sub broker for GĐ1–GĐ3 single-node Modular Monolith deployments.
///
/// Uses per-topic bounded [`tokio::sync::broadcast`] channels (never `unbounded_channel`) and
/// prunes idle topics automatically so memory stays strictly bounded on a 2 GB VPS.
pub struct InProcessBroker {
    topic_capacity: usize,
    topics: RwLock<HashMap<BrokerTopic, broadcast::Sender<BrokerMessage>>>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for InProcessBroker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let active_topics = self.active_topic_count();
        f.debug_struct("InProcessBroker")
            .field("topic_capacity", &self.topic_capacity)
            .field("active_topics", &active_topics)
            .finish_non_exhaustive()
    }
}

impl Default for InProcessBroker {
    fn default() -> Self {
        Self::new(DEFAULT_TOPIC_CAPACITY)
    }
}

impl InProcessBroker {
    /// Creates an in-process broker with a bounded per-topic capacity clamped to
    /// [`MIN_TOPIC_CAPACITY`]..=[`MAX_TOPIC_CAPACITY`].
    #[must_use]
    pub fn new(topic_capacity: usize) -> Self {
        Self::with_clock(topic_capacity, Arc::new(SystemClock))
    }

    /// Creates an in-process broker with an injectable [`Clock`] for deterministic tests.
    #[must_use]
    pub fn with_clock(topic_capacity: usize, clock: Arc<dyn Clock>) -> Self {
        Self {
            topic_capacity: topic_capacity.clamp(MIN_TOPIC_CAPACITY, MAX_TOPIC_CAPACITY),
            topics: RwLock::new(HashMap::new()),
            clock,
        }
    }

    /// Configured bounded capacity per topic.
    #[must_use]
    pub const fn topic_capacity(&self) -> usize {
        self.topic_capacity
    }

    /// Returns the number of topics currently tracked in memory.
    #[must_use]
    pub fn active_topic_count(&self) -> usize {
        match self.topics.read() {
            Ok(guard) => guard.len(),
            Err(poisoned) => poisoned.into_inner().len(),
        }
    }

    /// Removes topics with zero active subscribers to reclaim memory on idle rooms.
    pub fn prune_idle_topics(&self) -> usize {
        let mut guard = match self.topics.write() {
            Ok(g) => g,
            Err(poisoned) => {
                warn!(
                    service = "sync-engine",
                    "in_process_broker rwlock poisoned during prune; recovering"
                );
                poisoned.into_inner()
            }
        };
        let before = guard.len();
        guard.retain(|_, sender| sender.receiver_count() > 0);
        before.saturating_sub(guard.len())
    }

    fn lookup_sender(&self, topic: BrokerTopic) -> Option<broadcast::Sender<BrokerMessage>> {
        let guard = match self.topics.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.get(&topic).cloned()
    }

    fn subscribe_sync(&self, topic: BrokerTopic) -> BrokerSubscription {
        let mut guard = match self.topics.write() {
            Ok(g) => g,
            Err(poisoned) => {
                warn!(
                    service = "sync-engine",
                    "in_process_broker rwlock poisoned during subscribe; recovering"
                );
                poisoned.into_inner()
            }
        };
        let receiver = if let Some(sender) = guard.get(&topic) {
            sender.subscribe()
        } else {
            let (sender, receiver) = broadcast::channel(self.topic_capacity);
            guard.insert(topic, sender);
            receiver
        };
        BrokerSubscription { topic, receiver }
    }

    fn remove_if_empty(&self, topic: BrokerTopic) {
        let mut guard = match self.topics.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard
            .get(&topic)
            .is_some_and(|sender| sender.receiver_count() == 0)
        {
            guard.remove(&topic);
        }
    }
}

#[async_trait]
impl MessageBroker for InProcessBroker {
    async fn publish(&self, topic: BrokerTopic, event: BrokerEvent) -> Result<usize, AppError> {
        let event_kind = event.kind();
        let Some(sender) = self.lookup_sender(topic) else {
            return Ok(0);
        };

        let message = BrokerMessage {
            topic,
            event,
            published_at_ms: self.clock.now_unix_millis(),
        };

        if let Ok(delivered) = sender.send(message) {
            debug!(
                service = "sync-engine",
                event_kind, delivered, "broker published event"
            );
            Ok(delivered)
        } else {
            // All receivers dropped concurrently; clean up idle topic entry.
            self.remove_if_empty(topic);
            Ok(0)
        }
    }

    async fn subscribe(&self, topic: BrokerTopic) -> Result<BrokerSubscription, AppError> {
        // Lock is strictly synchronous and never held across `.await`.
        Ok(self.subscribe_sync(topic))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chat_common::clock::FixedClock;
    use chat_proto::v1 as proto;
    use chrono::{TimeZone, Utc};
    use uuid::Uuid;

    use super::{
        BrokerEvent, BrokerRecvError, BrokerTopic, InProcessBroker, MAX_TOPIC_CAPACITY,
        MIN_TOPIC_CAPACITY, MessageBroker as _, SessionRevokedSignal,
    };

    #[tokio::test]
    async fn in_process_broker_delivers_events_to_all_subscribers_on_topic() {
        // Arrange
        let fixed_time = Utc.with_ymd_and_hms(2026, 11, 22, 10, 0, 0).unwrap();
        let clock = Arc::new(FixedClock::new(fixed_time));
        let broker = InProcessBroker::with_clock(64, clock);
        let conv_id = Uuid::now_v7();
        let topic = BrokerTopic::Conversation(conv_id);
        let mut sub_a = broker.subscribe(topic).await.unwrap();
        let mut sub_b = broker.subscribe(topic).await.unwrap();

        let item = proto::MessageItem {
            server_msg_id: Uuid::now_v7().to_string(),
            conversation_id: conv_id.to_string(),
            timeline_epoch: 1,
            seq_id: 7,
            ..proto::MessageItem::default()
        };

        // Act
        let count = broker
            .publish(topic, BrokerEvent::MessageDelivered(Box::new(item.clone())))
            .await
            .unwrap();
        let msg_a = sub_a.recv().await.unwrap();
        let msg_b = sub_b.recv().await.unwrap();

        // Assert
        assert_eq!(count, 2);
        assert_eq!(msg_a.published_at_ms, fixed_time.timestamp_millis());
        assert_eq!(
            msg_a.event,
            BrokerEvent::MessageDelivered(Box::new(item.clone()))
        );
        assert_eq!(msg_b.event, BrokerEvent::MessageDelivered(Box::new(item)));
    }

    #[tokio::test]
    async fn in_process_broker_surfaces_lagged_error_when_bounded_capacity_exceeded() {
        // Arrange
        let broker = InProcessBroker::new(MIN_TOPIC_CAPACITY);
        let topic = BrokerTopic::SessionRevocations;
        let mut slow_sub = broker.subscribe(topic).await.unwrap();

        // Act: push more events than bounded capacity without draining
        for idx in 0..(MIN_TOPIC_CAPACITY + 5) {
            let signal = SessionRevokedSignal {
                user_id: Uuid::now_v7(),
                device_id: Uuid::now_v7(),
                revoked_session_ver: u32::try_from(idx + 1).unwrap(),
                reason: "USER_REVOKED".to_owned(),
            };
            broker
                .publish(topic, BrokerEvent::SessionRevoked(signal))
                .await
                .unwrap();
        }
        let recv_result = slow_sub.recv().await;

        // Assert
        assert_eq!(recv_result, Err(BrokerRecvError::Lagged { skipped: 5 }));
    }

    #[tokio::test]
    async fn in_process_broker_clamps_capacity_and_prunes_idle_topics() {
        // Arrange
        let broker_small = InProcessBroker::new(1);
        let broker_huge = InProcessBroker::new(1_000_000);
        let conv_id = Uuid::now_v7();
        let topic = BrokerTopic::Conversation(conv_id);

        // Act
        let sub = broker_small.subscribe(topic).await.unwrap();
        assert_eq!(broker_small.active_topic_count(), 1);
        drop(sub);
        let zero_delivered = broker_small
            .publish(
                topic,
                BrokerEvent::Typing(proto::TypingIndicator {
                    conversation_id: conv_id.to_string(),
                    user_id: Uuid::now_v7().to_string(),
                    is_typing: true,
                }),
            )
            .await
            .unwrap();

        // Assert
        assert_eq!(broker_small.topic_capacity(), MIN_TOPIC_CAPACITY);
        assert_eq!(broker_huge.topic_capacity(), MAX_TOPIC_CAPACITY);
        assert_eq!(zero_delivered, 0);
        assert_eq!(broker_small.active_topic_count(), 0);
    }

    #[tokio::test]
    async fn in_process_broker_prune_idle_topics_reclaims_unreferenced_entries() {
        // Arrange
        let broker = InProcessBroker::default();
        let topic_live = BrokerTopic::User(Uuid::now_v7());
        let topic_dead = BrokerTopic::User(Uuid::now_v7());
        let _keep_alive = broker.subscribe(topic_live).await.unwrap();
        let dropped = broker.subscribe(topic_dead).await.unwrap();
        drop(dropped);

        // Act
        let pruned = broker.prune_idle_topics();

        // Assert
        assert_eq!(pruned, 1);
        assert_eq!(broker.active_topic_count(), 1);
    }
}

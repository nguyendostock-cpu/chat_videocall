//! Pure domain types, topic definitions, and `MessageBroker` trait (0% SQL, 0% Clock).

use std::fmt;

use async_trait::async_trait;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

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
    pub(super) const fn new(
        topic: BrokerTopic,
        receiver: broadcast::Receiver<BrokerMessage>,
    ) -> Self {
        Self { topic, receiver }
    }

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

/// Clamps requested topic capacity strictly to [`MIN_TOPIC_CAPACITY`]..=[`MAX_TOPIC_CAPACITY`].
#[must_use]
pub(super) fn clamp_topic_capacity(requested: usize) -> usize {
    requested.clamp(MIN_TOPIC_CAPACITY, MAX_TOPIC_CAPACITY)
}

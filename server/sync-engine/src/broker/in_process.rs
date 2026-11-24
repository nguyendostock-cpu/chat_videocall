//! Bounded `InProcessBroker` adapter for GĐ1–GĐ3 single-node Modular Monolith deployments.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use tokio::sync::broadcast;
use tracing::{debug, warn};

use chat_common::clock::{Clock, SystemClock};
use chat_common::error::AppError;

use super::domain::{
    BrokerEvent, BrokerMessage, BrokerSubscription, BrokerTopic, DEFAULT_TOPIC_CAPACITY,
    MessageBroker, clamp_topic_capacity,
};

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
    /// [`super::MIN_TOPIC_CAPACITY`]..=[`super::MAX_TOPIC_CAPACITY`].
    #[must_use]
    pub fn new(topic_capacity: usize) -> Self {
        Self::with_clock(topic_capacity, Arc::new(SystemClock))
    }

    /// Creates an in-process broker with an injectable [`Clock`] for deterministic tests.
    #[must_use]
    pub fn with_clock(topic_capacity: usize, clock: Arc<dyn Clock>) -> Self {
        Self {
            topic_capacity: clamp_topic_capacity(topic_capacity),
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
        BrokerSubscription::new(topic, receiver)
    }

    /// Delivers an event directly to local subscribers with an explicit origin timestamp.
    pub(super) fn publish_local_with_timestamp(
        &self,
        topic: BrokerTopic,
        event: BrokerEvent,
        published_at_ms: i64,
    ) -> usize {
        let event_kind = event.kind();
        let Some(sender) = self.lookup_sender(topic) else {
            return 0;
        };
        let message = BrokerMessage {
            topic,
            event,
            published_at_ms,
        };
        if let Ok(delivered) = sender.send(message) {
            debug!(
                service = "sync-engine",
                event_kind, delivered, "broker published event"
            );
            delivered
        } else {
            self.remove_if_empty(topic);
            0
        }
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

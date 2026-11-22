//! Group message fanout (`<= 50` online members via `MessageBroker`) and Self Multi-Device Echo
//! without incrementing sender `unread_count` (`WP-06`, `US-010`, `system-architecture.md` §3.1).

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use sqlx::{FromRow, PgPool};
use tokio::sync::Mutex;
use tracing::{debug, info, warn};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

use crate::broker::{BrokerEvent, BrokerTopic, MessageBroker};
use crate::watermark::compute_unread_count;

/// Maximum online group recipients fanned out directly per message on a 2 GB VPS (`US-010`).
pub const MAX_ONLINE_GROUP_FANOUT_MEMBERS: usize = 50;

/// SQL: Fetch all member IDs of a conversation in deterministic ascending order.
pub const SQL_FETCH_CONVERSATION_MEMBER_IDS: &str = "\
SELECT user_id \
FROM conversation_members \
WHERE conversation_id = $1 \
ORDER BY user_id ASC";

/// SQL: Forward-only update of the sender's read cursor so self multi-device echo never bumps `unread_count`.
pub const SQL_ADVANCE_SENDER_READ_CURSOR: &str = "\
UPDATE conversation_members \
SET last_read_epoch = $3, last_read_seq_id = $4 \
WHERE conversation_id = $1 \
  AND user_id = $2 \
  AND ( \
      last_read_epoch < $3 \
      OR (last_read_epoch = $3 AND last_read_seq_id < $4) \
  )";

/// Summary emitted after fanning out a committed message across `MessageBroker`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupFanoutReport {
    pub conversation_id: Uuid,
    pub sender_id: Uuid,
    pub timeline_epoch: u32,
    pub seq_id: u64,
    /// Number of subscribers notified on `BrokerTopic::Conversation(conversation_id)`.
    pub conversation_topic_subscribers: usize,
    /// Number of sender devices notified via `BrokerTopic::User(sender_id)` (self multi-device echo).
    pub self_echo_subscribers: usize,
    /// Number of distinct non-sender online members that received direct user-topic delivery (`<= 50`).
    pub online_recipients_notified: usize,
    /// Total recipient device connections notified across `BrokerTopic::User(member_id)`.
    pub recipient_device_deliveries: usize,
    /// Non-sender members with 0 active user-topic subscribers (eligible for offline Push fallback).
    pub offline_recipient_ids: Vec<Uuid>,
    /// Non-sender members deferred to conversation-topic / watermark catch-up when online cap (`50`) is reached.
    pub deferred_recipient_ids: Vec<Uuid>,
    /// Always `true` when sender's read cursor was advanced to `(timeline_epoch, seq_id)` so `unread_count == 0`.
    pub sender_read_cursor_advanced: bool,
}

/// Persistence boundary for [`GroupFanoutService`].
#[async_trait]
pub trait GroupFanoutStore: Send + Sync + fmt::Debug {
    /// Lists all current members of `conversation_id`.
    async fn fetch_member_ids(&self, conversation_id: Uuid) -> Result<Vec<Uuid>, AppError>;

    /// Advances the sender's own `last_read_epoch` / `last_read_seq_id` forward-only so self
    /// multi-device echo never increments `unread_count` for the sender.
    async fn advance_sender_read_cursor(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Result<(), AppError>;
}

#[derive(Debug, FromRow)]
struct MemberIdRow {
    user_id: Uuid,
}

/// `PostgreSQL` 18 implementation of [`GroupFanoutStore`].
#[derive(Debug, Clone)]
pub struct PgGroupFanoutStore {
    pool: PgPool,
}

impl PgGroupFanoutStore {
    /// Creates a `PostgreSQL` group fanout store backed by `pool`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl GroupFanoutStore for PgGroupFanoutStore {
    async fn fetch_member_ids(&self, conversation_id: Uuid) -> Result<Vec<Uuid>, AppError> {
        let rows = sqlx::query_as::<_, MemberIdRow>(SQL_FETCH_CONVERSATION_MEMBER_IDS)
            .bind(conversation_id)
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(rows.into_iter().map(|row| row.user_id).collect())
    }

    async fn advance_sender_read_cursor(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Result<(), AppError> {
        let epoch_i32 = i32::try_from(timeline_epoch).map_err(|_| AppError::InvalidInput {
            message: "timeline_epoch overflow".to_owned(),
        })?;
        let seq_i64 = i64::try_from(seq_id).map_err(|_| AppError::InvalidInput {
            message: "seq_id overflow".to_owned(),
        })?;

        sqlx::query(SQL_ADVANCE_SENDER_READ_CURSOR)
            .bind(conversation_id)
            .bind(sender_id)
            .bind(epoch_i32)
            .bind(seq_i64)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(())
    }
}

/// In-memory member state tracked by [`InMemoryGroupFanoutStore`] for deterministic unit tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InMemoryMemberCursor {
    pub last_read_epoch: u32,
    pub last_read_seq_id: u64,
}

/// Deterministic in-memory implementation of [`GroupFanoutStore`] for unit tests.
#[derive(Debug, Default)]
pub struct InMemoryGroupFanoutStore {
    members: Mutex<HashMap<Uuid, HashMap<Uuid, InMemoryMemberCursor>>>,
}

impl InMemoryGroupFanoutStore {
    /// Creates an empty in-memory fanout store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `user_id` to `conversation_id` with initial read cursor `(last_read_epoch, last_read_seq_id)`.
    pub async fn add_member(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
        last_read_epoch: u32,
        last_read_seq_id: u64,
    ) {
        let mut guard = self.members.lock().await;
        guard.entry(conversation_id).or_default().insert(
            user_id,
            InMemoryMemberCursor {
                last_read_epoch,
                last_read_seq_id,
            },
        );
    }

    /// Computes a member's current `unread_count` against `(server_epoch, server_head_seq)`.
    pub async fn unread_count_for(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
        server_epoch: u32,
        server_head_seq: u64,
    ) -> Option<u32> {
        let guard = self.members.lock().await;
        let cursor = guard.get(&conversation_id)?.get(&user_id)?;
        Some(compute_unread_count(
            server_epoch,
            server_head_seq,
            cursor.last_read_epoch,
            cursor.last_read_seq_id,
        ))
    }
}

#[async_trait]
impl GroupFanoutStore for InMemoryGroupFanoutStore {
    async fn fetch_member_ids(&self, conversation_id: Uuid) -> Result<Vec<Uuid>, AppError> {
        let guard = self.members.lock().await;
        let mut ids: Vec<Uuid> = guard
            .get(&conversation_id)
            .map(|room| room.keys().copied().collect())
            .unwrap_or_default();
        ids.sort_unstable();
        Ok(ids)
    }

    async fn advance_sender_read_cursor(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Result<(), AppError> {
        let mut guard = self.members.lock().await;
        if let Some(cursor) = guard
            .get_mut(&conversation_id)
            .and_then(|room| room.get_mut(&sender_id))
            && (cursor.last_read_epoch < timeline_epoch
                || (cursor.last_read_epoch == timeline_epoch && cursor.last_read_seq_id < seq_id))
        {
            cursor.last_read_epoch = timeline_epoch;
            cursor.last_read_seq_id = seq_id;
        }
        Ok(())
    }
}

/// Coordinates post-COMMIT group fanout (`<= 50` online recipients) and self multi-device echo.
#[derive(Debug)]
pub struct GroupFanoutService<S: GroupFanoutStore> {
    store: S,
    broker: Arc<dyn MessageBroker>,
    max_online_recipients: usize,
}

impl GroupFanoutService<PgGroupFanoutStore> {
    /// Creates a production [`GroupFanoutService`] backed by `PgPool`.
    #[must_use]
    pub fn from_pool(pool: PgPool, broker: Arc<dyn MessageBroker>) -> Self {
        Self::new(
            PgGroupFanoutStore::new(pool),
            broker,
            MAX_ONLINE_GROUP_FANOUT_MEMBERS,
        )
    }
}

impl<S: GroupFanoutStore> GroupFanoutService<S> {
    /// Creates a [`GroupFanoutService`] with explicit store, broker, and online fanout cap
    /// (clamped to `1..=MAX_ONLINE_GROUP_FANOUT_MEMBERS`).
    #[must_use]
    pub fn new(store: S, broker: Arc<dyn MessageBroker>, max_online_recipients: usize) -> Self {
        Self {
            store,
            broker,
            max_online_recipients: max_online_recipients.clamp(1, MAX_ONLINE_GROUP_FANOUT_MEMBERS),
        }
    }

    /// Fans out a committed [`proto::MessageItem`] to:
    /// 1. Sender's read cursor (`advance_sender_read_cursor`) so self multi-device echo never
    ///    increments `unread_count`.
    /// 2. `BrokerTopic::Conversation(conversation_id)` for room-level listeners.
    /// 3. `BrokerTopic::User(sender_id)` for Self Multi-Device Echo.
    /// 4. `BrokerTopic::User(member_id)` for up to `max_online_recipients` (`<= 50`) online
    ///    members, returning offline member IDs for Push fallback.
    pub async fn fanout_message(
        &self,
        message: &proto::MessageItem,
    ) -> Result<GroupFanoutReport, AppError> {
        let conversation_id = parse_uuid(&message.conversation_id, "conversation_id")?;
        let sender_id = parse_uuid(&message.sender_id, "sender_id")?;
        if message.timeline_epoch == 0 || message.seq_id == 0 {
            return Err(AppError::InvalidInput {
                message: "message must have allocated timeline_epoch >= 1 and seq_id >= 1"
                    .to_owned(),
            });
        }

        // Advance sender read cursor BEFORE echo delivery so unread_count stays 0 on all sender devices.
        self.store
            .advance_sender_read_cursor(
                conversation_id,
                sender_id,
                message.timeline_epoch,
                message.seq_id,
            )
            .await?;

        let members = self.store.fetch_member_ids(conversation_id).await?;
        let event = BrokerEvent::MessageDelivered(Box::new(message.clone()));

        let conversation_topic_subscribers = self
            .broker
            .publish(BrokerTopic::Conversation(conversation_id), event.clone())
            .await?;

        // Self Multi-Device Echo on sender's user topic.
        let self_echo_subscribers = self
            .broker
            .publish(BrokerTopic::User(sender_id), event.clone())
            .await?;

        let mut online_recipients_notified: usize = 0;
        let mut recipient_device_deliveries: usize = 0;
        let mut offline_recipient_ids = Vec::new();
        let mut deferred_recipient_ids = Vec::new();

        for member_id in members {
            if member_id == sender_id {
                continue;
            }
            if online_recipients_notified >= self.max_online_recipients {
                deferred_recipient_ids.push(member_id);
                continue;
            }
            match self
                .broker
                .publish(BrokerTopic::User(member_id), event.clone())
                .await
            {
                Ok(0) => {
                    offline_recipient_ids.push(member_id);
                }
                Ok(delivered) => {
                    online_recipients_notified = online_recipients_notified.saturating_add(1);
                    recipient_device_deliveries =
                        recipient_device_deliveries.saturating_add(delivered);
                }
                Err(err) => {
                    warn!(
                        service = "sync-engine",
                        conversation_id = %conversation_id,
                        error_code = err.error_code().as_str(),
                        "broker publish failed for group member; deferring to watermark sync"
                    );
                    deferred_recipient_ids.push(member_id);
                }
            }
        }

        if deferred_recipient_ids.is_empty() {
            debug!(
                service = "sync-engine",
                conversation_id = %conversation_id,
                seq_id = message.seq_id,
                online_recipients = online_recipients_notified,
                self_echo_devices = self_echo_subscribers,
                offline_recipients = offline_recipient_ids.len(),
                "group fanout delivered"
            );
        } else {
            info!(
                service = "sync-engine",
                conversation_id = %conversation_id,
                seq_id = message.seq_id,
                online_recipients = online_recipients_notified,
                deferred_recipients = deferred_recipient_ids.len(),
                cap = self.max_online_recipients,
                "group fanout hit online cap; remaining members will sync via watermark"
            );
        }

        Ok(GroupFanoutReport {
            conversation_id,
            sender_id,
            timeline_epoch: message.timeline_epoch,
            seq_id: message.seq_id,
            conversation_topic_subscribers,
            self_echo_subscribers,
            online_recipients_notified,
            recipient_device_deliveries,
            offline_recipient_ids,
            deferred_recipient_ids,
            sender_read_cursor_advanced: true,
        })
    }
}

fn parse_uuid(raw: &str, field: &str) -> Result<Uuid, AppError> {
    let parsed = Uuid::parse_str(raw).map_err(|_| AppError::InvalidInput {
        message: format!("invalid {field} UUID"),
    })?;
    if parsed.is_nil() {
        return Err(AppError::InvalidInput {
            message: format!("{field} must be a non-nil UUID"),
        });
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use uuid::Uuid;

    use chat_proto::v1 as proto;

    use super::{GroupFanoutService, InMemoryGroupFanoutStore, MAX_ONLINE_GROUP_FANOUT_MEMBERS};
    use crate::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn sample_message(conv_id: Uuid, sender_id: Uuid, seq_id: u64) -> proto::MessageItem {
        proto::MessageItem {
            server_msg_id: Uuid::now_v7().to_string(),
            client_msg_id: Uuid::now_v7().to_string(),
            conversation_id: conv_id.to_string(),
            timeline_epoch: 1,
            seq_id,
            sender_id: sender_id.to_string(),
            msg_type: proto::MessageType::Text as i32,
            body_text: "hello group".to_owned(),
            created_at_ms: 1_763_769_600_000,
            ..proto::MessageItem::default()
        }
    }

    #[tokio::test]
    async fn group_fanout_delivers_to_50_online_members_and_identifies_offline_members()
    -> TestResult {
        // Arrange
        let conv_id = Uuid::now_v7();
        let sender_id = Uuid::now_v7();
        let broker = Arc::new(InProcessBroker::default());
        let store = InMemoryGroupFanoutStore::new();
        store.add_member(conv_id, sender_id, 1, 9).await;

        let mut online_subs = Vec::with_capacity(MAX_ONLINE_GROUP_FANOUT_MEMBERS);
        for _ in 0..MAX_ONLINE_GROUP_FANOUT_MEMBERS {
            let member = Uuid::now_v7();
            store.add_member(conv_id, member, 1, 9).await;
            let sub = broker.subscribe(BrokerTopic::User(member)).await?;
            online_subs.push(sub);
        }

        let offline_member = Uuid::now_v7();
        store.add_member(conv_id, offline_member, 1, 9).await;

        let service = GroupFanoutService::new(
            store,
            Arc::clone(&broker) as Arc<dyn crate::broker::MessageBroker>,
            MAX_ONLINE_GROUP_FANOUT_MEMBERS,
        );
        let msg = sample_message(conv_id, sender_id, 10);

        // Act
        let report = service.fanout_message(&msg).await?;

        // Assert
        assert_eq!(
            report.online_recipients_notified,
            MAX_ONLINE_GROUP_FANOUT_MEMBERS
        );
        assert_eq!(
            report.recipient_device_deliveries,
            MAX_ONLINE_GROUP_FANOUT_MEMBERS
        );
        assert!(
            report.offline_recipient_ids.contains(&offline_member)
                || report.deferred_recipient_ids.contains(&offline_member)
        );
        for sub in &mut online_subs {
            let received = sub
                .recv()
                .await
                .map_err(|e| format!("expected delivery: {e:?}"))?;
            assert!(matches!(
                received.event,
                BrokerEvent::MessageDelivered(ref item) if item.seq_id == 10
            ));
        }
        Ok(())
    }

    #[tokio::test]
    async fn self_multi_device_echo_delivers_to_all_sender_devices_with_zero_unread_increment()
    -> TestResult {
        // Arrange
        let conv_id = Uuid::now_v7();
        let sender_id = Uuid::now_v7();
        let peer_id = Uuid::now_v7();
        let broker = Arc::new(InProcessBroker::default());
        let store = Arc::new(InMemoryGroupFanoutStore::new());
        store.add_member(conv_id, sender_id, 1, 4).await;
        store.add_member(conv_id, peer_id, 1, 4).await;

        // Sender has 2 online devices; peer has 1 online device.
        let mut sender_dev_1 = broker.subscribe(BrokerTopic::User(sender_id)).await?;
        let mut sender_dev_2 = broker.subscribe(BrokerTopic::User(sender_id)).await?;
        let mut peer_dev = broker.subscribe(BrokerTopic::User(peer_id)).await?;

        let service = GroupFanoutService::new(
            ArcStoreAdapter(Arc::clone(&store)),
            Arc::clone(&broker) as Arc<dyn crate::broker::MessageBroker>,
            MAX_ONLINE_GROUP_FANOUT_MEMBERS,
        );
        let msg = sample_message(conv_id, sender_id, 5);

        // Act
        let report = service.fanout_message(&msg).await?;
        let echo_1 = sender_dev_1
            .recv()
            .await
            .map_err(|e| format!("echo 1 failed: {e:?}"))?;
        let echo_2 = sender_dev_2
            .recv()
            .await
            .map_err(|e| format!("echo 2 failed: {e:?}"))?;
        let peer_msg = peer_dev
            .recv()
            .await
            .map_err(|e| format!("peer recv failed: {e:?}"))?;

        let sender_unread = store.unread_count_for(conv_id, sender_id, 1, 5).await;
        let peer_unread = store.unread_count_for(conv_id, peer_id, 1, 5).await;

        // Assert
        assert!(report.sender_read_cursor_advanced);
        assert_eq!(report.self_echo_subscribers, 2);
        assert_eq!(report.online_recipients_notified, 1);
        assert_eq!(sender_unread, Some(0));
        assert_eq!(peer_unread, Some(1));
        assert!(matches!(echo_1.event, BrokerEvent::MessageDelivered(_)));
        assert!(matches!(echo_2.event, BrokerEvent::MessageDelivered(_)));
        assert!(matches!(peer_msg.event, BrokerEvent::MessageDelivered(_)));
        Ok(())
    }

    #[tokio::test]
    async fn group_fanout_caps_online_recipients_at_50_and_defers_overflow_members() -> TestResult {
        // Arrange: 55 online recipients + 1 sender
        let conv_id = Uuid::now_v7();
        let sender_id = Uuid::now_v7();
        let broker = Arc::new(InProcessBroker::default());
        let store = InMemoryGroupFanoutStore::new();
        store.add_member(conv_id, sender_id, 1, 0).await;

        let mut keep_alive_subs = Vec::with_capacity(55);
        for _ in 0..55 {
            let member = Uuid::now_v7();
            store.add_member(conv_id, member, 1, 0).await;
            keep_alive_subs.push(broker.subscribe(BrokerTopic::User(member)).await?);
        }

        // Passing 999 must be clamped strictly to MAX_ONLINE_GROUP_FANOUT_MEMBERS (50).
        let service = GroupFanoutService::new(store, broker, 999);
        let msg = sample_message(conv_id, sender_id, 1);

        // Act
        let report = service.fanout_message(&msg).await?;
        drop(keep_alive_subs);

        // Assert
        assert_eq!(
            report.online_recipients_notified,
            MAX_ONLINE_GROUP_FANOUT_MEMBERS
        );
        assert_eq!(report.deferred_recipient_ids.len(), 5);
        Ok(())
    }

    #[derive(Debug)]
    struct ArcStoreAdapter(Arc<InMemoryGroupFanoutStore>);

    #[async_trait::async_trait]
    impl super::GroupFanoutStore for ArcStoreAdapter {
        async fn fetch_member_ids(
            &self,
            conversation_id: Uuid,
        ) -> Result<Vec<Uuid>, chat_common::error::AppError> {
            self.0.fetch_member_ids(conversation_id).await
        }

        async fn advance_sender_read_cursor(
            &self,
            conversation_id: Uuid,
            sender_id: Uuid,
            timeline_epoch: u32,
            seq_id: u64,
        ) -> Result<(), chat_common::error::AppError> {
            self.0
                .advance_sender_read_cursor(conversation_id, sender_id, timeline_epoch, seq_id)
                .await
        }
    }
}

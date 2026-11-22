//! Group message fanout (`<= 50` online members via `MessageBroker`) and Self Multi-Device Echo
//! without incrementing sender `unread_count` (`WP-06`, `US-010`, `system-architecture.md` §3.1).

use std::sync::Arc;

use sqlx::PgPool;
use tracing::{debug, info, warn};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

use crate::broker::{BrokerEvent, BrokerTopic, MessageBroker};

mod domain;
mod repo;

pub use domain::{GroupFanoutReport, MAX_ONLINE_GROUP_FANOUT_MEMBERS};
pub use repo::{
    GroupFanoutStore, InMemoryGroupFanoutStore, InMemoryMemberCursor, PgGroupFanoutStore,
    SQL_ADVANCE_SENDER_READ_CURSOR, SQL_FETCH_CONVERSATION_MEMBER_IDS,
};

use domain::{ValidatedFanoutTarget, clamp_online_recipients, parse_fanout_target};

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
            max_online_recipients: clamp_online_recipients(max_online_recipients),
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
        self.fanout_message_with_options(message, true).await
    }

    /// Fans out a committed [`proto::MessageItem`], optionally skipping the redundant
    /// `advance_sender_read_cursor` write when the allocator already updated it on commit.
    pub async fn fanout_message_with_options(
        &self,
        message: &proto::MessageItem,
        update_sender_cursor: bool,
    ) -> Result<GroupFanoutReport, AppError> {
        let target = parse_fanout_target(message)?;

        if update_sender_cursor {
            // Advance sender read cursor BEFORE echo delivery so unread_count stays 0 on all sender devices.
            self.store
                .advance_sender_read_cursor(
                    target.conversation_id,
                    target.sender_id,
                    target.timeline_epoch,
                    target.seq_id,
                )
                .await?;
        }

        let members = self.store.fetch_member_ids(target.conversation_id).await?;
        let event = BrokerEvent::MessageDelivered(Box::new(message.clone()));

        let conversation_topic_subscribers = self
            .broker
            .publish(
                BrokerTopic::Conversation(target.conversation_id),
                event.clone(),
            )
            .await?;
        let self_echo_subscribers = self
            .broker
            .publish(BrokerTopic::User(target.sender_id), event.clone())
            .await?;

        let delivery = self.deliver_to_members(&target, members, &event).await;
        self.log_fanout_outcome(&target, self_echo_subscribers, &delivery);

        Ok(GroupFanoutReport {
            conversation_id: target.conversation_id,
            sender_id: target.sender_id,
            timeline_epoch: target.timeline_epoch,
            seq_id: target.seq_id,
            conversation_topic_subscribers,
            self_echo_subscribers,
            online_recipients_notified: delivery.online_recipients_notified,
            recipient_device_deliveries: delivery.recipient_device_deliveries,
            offline_recipient_ids: delivery.offline_recipient_ids,
            deferred_recipient_ids: delivery.deferred_recipient_ids,
            sender_read_cursor_advanced: update_sender_cursor,
        })
    }

    async fn deliver_to_members(
        &self,
        target: &ValidatedFanoutTarget,
        members: Vec<Uuid>,
        event: &BrokerEvent,
    ) -> MemberDeliveryStats {
        let mut stats = MemberDeliveryStats::default();
        for member_id in members {
            if member_id == target.sender_id {
                continue;
            }
            if stats.online_recipients_notified >= self.max_online_recipients {
                stats.deferred_recipient_ids.push(member_id);
                continue;
            }
            match self
                .broker
                .publish(BrokerTopic::User(member_id), event.clone())
                .await
            {
                Ok(0) => stats.offline_recipient_ids.push(member_id),
                Ok(delivered) => {
                    stats.online_recipients_notified =
                        stats.online_recipients_notified.saturating_add(1);
                    stats.recipient_device_deliveries =
                        stats.recipient_device_deliveries.saturating_add(delivered);
                }
                Err(err) => {
                    warn!(
                        service = "sync-engine",
                        conversation_id = %target.conversation_id,
                        error_code = err.error_code().as_str(),
                        "broker publish failed for group member; deferring to watermark sync"
                    );
                    stats.deferred_recipient_ids.push(member_id);
                }
            }
        }
        stats
    }

    fn log_fanout_outcome(
        &self,
        target: &ValidatedFanoutTarget,
        self_echo_subscribers: usize,
        delivery: &MemberDeliveryStats,
    ) {
        if delivery.deferred_recipient_ids.is_empty() {
            log_fanout_delivered(target, self_echo_subscribers, delivery);
        } else {
            log_fanout_capped(target, self.max_online_recipients, delivery);
        }
    }
}

fn log_fanout_delivered(
    target: &ValidatedFanoutTarget,
    self_echo_subscribers: usize,
    delivery: &MemberDeliveryStats,
) {
    debug!(
        service = "sync-engine",
        conversation_id = %target.conversation_id,
        seq_id = target.seq_id,
        online_recipients = delivery.online_recipients_notified,
        self_echo_devices = self_echo_subscribers,
        offline_recipients = delivery.offline_recipient_ids.len(),
        "group fanout delivered"
    );
}

fn log_fanout_capped(target: &ValidatedFanoutTarget, cap: usize, delivery: &MemberDeliveryStats) {
    info!(
        service = "sync-engine",
        conversation_id = %target.conversation_id,
        seq_id = target.seq_id,
        online_recipients = delivery.online_recipients_notified,
        deferred_recipients = delivery.deferred_recipient_ids.len(),
        cap,
        "group fanout hit online cap; remaining members will sync via watermark"
    );
}

#[derive(Default)]
struct MemberDeliveryStats {
    online_recipients_notified: usize,
    recipient_device_deliveries: usize,
    offline_recipient_ids: Vec<Uuid>,
    deferred_recipient_ids: Vec<Uuid>,
}

#[cfg(test)]
mod tests;

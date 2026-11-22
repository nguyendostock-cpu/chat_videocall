//! Partition-pruned message edit/revoke and 90-180d revocation tombstones (`WP-06`, `US-011`,
//! `BLK-G2-03`, `HRK-G2-02`).
//!
//! Enforces Gate 2 invariants:
//! - Partition Pruning `[day - 1d, day + 2d)` combined with `PRIMARY KEY (conversation_id,
//!   timeline_epoch, seq_id, created_at)` so Edit/Revoke hits the exact daily partition in `< 0.1ms`
//!   without millisecond vs. microsecond rounding mismatches (`BLK-G2-03`).
//! - Edit restricted to author, `TEXT` messages only, `<= 16_384` UTF-8 bytes, within
//!   `RuntimeConfig::edit_window_secs` (default 24h; expired -> `403 FORBIDDEN`).
//! - Revoke clears `body_text` & `media_id`, writes a monotonic `message_tombstones` row
//!   (`id BIGINT IDENTITY`, 90–180d retention), marks `media_objects.status = 'REVOKED'` inside the
//!   DB transaction, and strictly POST-COMMIT deletes BOTH `object_key` and `thumbnail_object_key`
//!   via [`ObjectStorage::delete_objects`] (`MED-G2-01`, `HRK-G2-01`) before publishing
//!   [`BrokerEvent::MessageRevoked`].

use std::sync::Arc;

use chrono::Duration;
use sqlx::PgPool;
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::{Clock, SystemClock};
use chat_common::config::RuntimeConfigStore;
use chat_common::error::AppError;
use chat_common::storage::ObjectStorage;
use chat_proto::v1 as proto;

use crate::broker::{BrokerEvent, BrokerTopic, MessageBroker};

mod domain;
mod in_memory;
mod repo;

pub use domain::{
    DEFAULT_TOMBSTONE_RETENTION_DAYS, EditMessageInput, EditMessageOutcome,
    MAX_TOMBSTONE_RETENTION_DAYS, MIN_TOMBSTONE_RETENTION_DAYS, PARTITION_PRUNE_AFTER_DAYS,
    PARTITION_PRUNE_BEFORE_DAYS, PartitionPruneWindow, RevokeMessageInput, RevokeMessageOutcome,
};
pub use in_memory::{InMemoryMessageRecord, InMemoryTombstoneStore};
pub use repo::{
    PgTombstoneStore, RevokeDbCommit, SQL_MARK_MEDIA_OBJECT_REVOKED, SQL_SELECT_MEMBER_ROLE,
    SQL_SELECT_MESSAGE_PK_PRUNED, SQL_UPDATE_EDIT_MESSAGE_PK_PRUNED,
    SQL_UPDATE_REVOKE_MESSAGE_PK_PRUNED, SQL_UPSERT_TOMBSTONE, TombstoneStore,
};

use domain::{clamp_retention_days, stored_tombstone_to_proto};

/// Orchestrates partition-pruned Edit/Revoke, post-COMMIT media deletion, and broker fanout.
#[derive(Debug)]
pub struct TombstoneService<S: TombstoneStore> {
    store: S,
    storage: Arc<dyn ObjectStorage>,
    broker: Arc<dyn MessageBroker>,
    config_store: Arc<RuntimeConfigStore>,
    clock: Arc<dyn Clock>,
    tombstone_retention_days: i64,
}

impl TombstoneService<PgTombstoneStore> {
    /// Convenience constructor wired to `PgPool` and [`SystemClock`].
    #[must_use]
    pub fn from_pool(
        pool: PgPool,
        storage: Arc<dyn ObjectStorage>,
        broker: Arc<dyn MessageBroker>,
        config_store: Arc<RuntimeConfigStore>,
    ) -> Self {
        Self::new(
            PgTombstoneStore::new(pool),
            storage,
            broker,
            config_store,
            Arc::new(SystemClock),
            DEFAULT_TOMBSTONE_RETENTION_DAYS,
        )
    }
}

impl<S: TombstoneStore> TombstoneService<S> {
    /// Creates a [`TombstoneService`] with explicit dependencies and retention window (clamped to `90..=180` days).
    #[must_use]
    pub fn new(
        store: S,
        storage: Arc<dyn ObjectStorage>,
        broker: Arc<dyn MessageBroker>,
        config_store: Arc<RuntimeConfigStore>,
        clock: Arc<dyn Clock>,
        tombstone_retention_days: i64,
    ) -> Self {
        Self {
            store,
            storage,
            broker,
            config_store,
            clock,
            tombstone_retention_days: clamp_retention_days(tombstone_retention_days),
        }
    }

    /// Edits a text message within `RuntimeConfig::edit_window_secs` and publishes
    /// [`BrokerEvent::MessageEdited`] strictly post-COMMIT.
    pub async fn edit_message(
        &self,
        actor_user_id: Uuid,
        input: &EditMessageInput,
    ) -> Result<EditMessageOutcome, AppError> {
        let window = input.validate()?;
        let now = self.clock.now_utc();
        let edit_window_secs = self.config_store.load().edit_window_secs;

        let outcome = self
            .store
            .edit_message_tx(actor_user_id, input, window, now, edit_window_secs)
            .await?;

        self.publish_event(
            outcome.conversation_id,
            BrokerEvent::MessageEdited(outcome.to_proto_event()),
            "MessageEdited",
        )
        .await;

        info!(
            service = "sync-engine",
            conversation_id = %outcome.conversation_id,
            server_msg_id = %outcome.server_msg_id,
            "committed partition-pruned message edit"
        );
        Ok(outcome)
    }

    /// Revokes a message, persists a 90–180d `message_tombstones` row, deletes BOTH `object_key`
    /// and `thumbnail_object_key` strictly post-COMMIT, and publishes [`BrokerEvent::MessageRevoked`].
    pub async fn revoke_message(
        &self,
        actor_user_id: Uuid,
        input: &RevokeMessageInput,
    ) -> Result<RevokeMessageOutcome, AppError> {
        let window = input.validate()?;
        let now = self.clock.now_utc();
        let expires_at = now + Duration::days(self.tombstone_retention_days);

        let committed = self
            .store
            .revoke_message_tx(actor_user_id, input, window, now, expires_at)
            .await?;

        let deleted_media_keys = self
            .delete_revoked_media_post_commit(input, &committed.media_keys_to_delete)
            .await;

        let proto_tombstone = stored_tombstone_to_proto(&committed.tombstone)?;
        let event = proto::MessageRevokedEvent {
            tombstone: Some(proto_tombstone.clone()),
        };

        self.publish_event(
            input.conversation_id,
            BrokerEvent::MessageRevoked(event),
            "MessageRevoked",
        )
        .await;

        info!(
            service = "sync-engine",
            conversation_id = %input.conversation_id,
            server_msg_id = %input.server_msg_id,
            tombstone_id = proto_tombstone.tombstone_id,
            deleted_objects = deleted_media_keys.len(),
            "committed partition-pruned message revocation"
        );

        Ok(RevokeMessageOutcome {
            tombstone: proto_tombstone,
            deleted_media_keys,
        })
    }

    async fn delete_revoked_media_post_commit(
        &self,
        input: &RevokeMessageInput,
        keys: &[String],
    ) -> Vec<String> {
        if keys.is_empty() {
            return Vec::new();
        }
        match self.storage.delete_objects(keys).await {
            Ok(()) => keys.to_vec(),
            Err(err) => {
                warn!(
                    service = "sync-engine",
                    conversation_id = %input.conversation_id,
                    server_msg_id = %input.server_msg_id,
                    key_count = keys.len(),
                    error_code = err.error_code().as_str(),
                    "post-commit object storage deletion failed for revoked media"
                );
                Vec::new()
            }
        }
    }

    async fn publish_event(&self, conversation_id: Uuid, event: BrokerEvent, label: &'static str) {
        if let Err(err) = self
            .broker
            .publish(BrokerTopic::Conversation(conversation_id), event)
            .await
        {
            warn!(
                service = "sync-engine",
                conversation_id = %conversation_id,
                event_label = label,
                error_code = err.error_code().as_str(),
                "failed to publish event to broker"
            );
        }
    }
}

#[cfg(test)]
mod tests;

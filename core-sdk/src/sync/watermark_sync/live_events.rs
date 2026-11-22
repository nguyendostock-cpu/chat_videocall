//! Live `ConversationEvent` and `UserBlockSyncEvent` handlers for [`WatermarkSyncEngine`].

use chat_proto::v1 as proto;
use tracing::debug;

use crate::storage::{ConversationMemberRow, UserCacheRecord};
use crate::transport::{SdkEvent, TransportError};

use super::WatermarkSyncEngine;
use super::domain::map_proto_member_role;

impl WatermarkSyncEngine {
    /// Applies a live `ConversationEvent` pushed over WebSocket, updating `conversations` and
    /// `conversation_members_cache` and emitting the corresponding [`SdkEvent`] (`HRK-G3-02`).
    pub async fn apply_live_conversation_event(
        &self,
        evt: &proto::ConversationEvent,
        current_user_id: Option<&str>,
        event_ts_ms: i64,
    ) -> Result<(), TransportError> {
        if evt.conversation_id.trim().is_empty() {
            return Ok(());
        }
        match evt.event_kind.as_str() {
            "CREATED" => self.apply_conversation_created(evt, event_ts_ms).await,
            "UPDATED" => self.apply_conversation_title_update(evt, event_ts_ms).await,
            "MEMBER_ADDED" | "ROLE_CHANGED" => {
                self.apply_member_added_or_role_changed(evt, current_user_id, event_ts_ms)
                    .await
            }
            "MEMBER_REMOVED" => self.apply_member_removed(evt, current_user_id).await,
            other => {
                log_unhandled_conversation_event(&evt.conversation_id, other);
                Ok(())
            }
        }
    }

    /// Applies an inline `MessageItem.system_event` during sync batch persistence.
    pub(super) async fn apply_conversation_event(
        &self,
        evt: &proto::ConversationEvent,
        event_ts_ms: i64,
    ) -> Result<(), TransportError> {
        self.apply_live_conversation_event(evt, None, event_ts_ms)
            .await
    }

    /// Applies a live `UserBlockSyncEvent` pushed over WebSocket into `users_cache.is_blocked`
    /// and emits [`SdkEvent::UserBlockSynced`] (`HRK-G3-02`).
    pub async fn apply_live_user_block_event(
        &self,
        evt: &proto::UserBlockSyncEvent,
    ) -> Result<(), TransportError> {
        if evt.blocked_user_id.trim().is_empty() {
            return Ok(());
        }
        let existing = self
            .storage
            .reader()
            .get_user_cache(&evt.blocked_user_id)
            .await?;
        let record = match existing {
            Some(mut cached) => {
                cached.is_blocked = evt.is_blocked;
                cached.updated_at_ms = evt.updated_at_ms;
                cached
            }
            None => UserCacheRecord {
                id: evt.blocked_user_id.clone(),
                username: evt.blocked_user_id.clone(),
                display_name: evt.blocked_user_id.clone(),
                avatar_media_id: None,
                is_blocked: evt.is_blocked,
                updated_at_ms: evt.updated_at_ms,
            },
        };
        self.storage.writer().upsert_user_cache(record).await?;
        self.emit_event(SdkEvent::UserBlockSynced {
            blocked_user_id: evt.blocked_user_id.clone(),
            is_blocked: evt.is_blocked,
            updated_at_ms: evt.updated_at_ms,
        });
        Ok(())
    }

    async fn apply_conversation_created(
        &self,
        evt: &proto::ConversationEvent,
        event_ts_ms: i64,
    ) -> Result<(), TransportError> {
        self.ensure_conversation_exists(&evt.conversation_id, evt.timeline_epoch, event_ts_ms)
            .await?;
        if let Some(mut conv) = self.get_conversation_row(&evt.conversation_id).await? {
            if !evt.new_title.is_empty() {
                conv.title = Some(evt.new_title.clone());
                "GROUP".clone_into(&mut conv.conv_type);
            }
            conv.updated_at_ms = event_ts_ms;
            self.storage.writer().upsert_conversation(conv).await?;
        }
        self.emit_event(SdkEvent::ConversationUpserted {
            conversation_id: evt.conversation_id.clone(),
        });
        Ok(())
    }

    async fn apply_member_added_or_role_changed(
        &self,
        evt: &proto::ConversationEvent,
        current_user_id: Option<&str>,
        event_ts_ms: i64,
    ) -> Result<(), TransportError> {
        if !evt.target_user_id.is_empty() {
            let role = map_proto_member_role(evt.new_role);
            self.storage
                .writer()
                .upsert_conversation_member(ConversationMemberRow {
                    conversation_id: evt.conversation_id.clone(),
                    user_id: evt.target_user_id.clone(),
                    role: role.to_owned(),
                    joined_at_ms: event_ts_ms,
                })
                .await?;
            if current_user_id.is_some_and(|me| me == evt.target_user_id)
                && let Some(mut conv) = self.get_conversation_row(&evt.conversation_id).await?
            {
                conv.my_role = role.to_owned();
                conv.updated_at_ms = event_ts_ms;
                self.storage.writer().upsert_conversation(conv).await?;
                self.emit_event(SdkEvent::ConversationUpserted {
                    conversation_id: evt.conversation_id.clone(),
                });
            }
        }
        self.emit_event(SdkEvent::ConversationMembersChanged {
            conversation_id: evt.conversation_id.clone(),
        });
        Ok(())
    }

    async fn apply_member_removed(
        &self,
        evt: &proto::ConversationEvent,
        current_user_id: Option<&str>,
    ) -> Result<(), TransportError> {
        if current_user_id.is_some_and(|me| me == evt.target_user_id) {
            self.storage
                .writer()
                .delete_conversation(&evt.conversation_id)
                .await?;
            self.emit_event(SdkEvent::ConversationRemoved {
                conversation_id: evt.conversation_id.clone(),
            });
            return Ok(());
        }
        if !evt.target_user_id.is_empty() {
            self.storage
                .writer()
                .remove_conversation_member(&evt.conversation_id, &evt.target_user_id)
                .await?;
        }
        self.emit_event(SdkEvent::ConversationMembersChanged {
            conversation_id: evt.conversation_id.clone(),
        });
        Ok(())
    }

    async fn apply_conversation_title_update(
        &self,
        evt: &proto::ConversationEvent,
        event_ts_ms: i64,
    ) -> Result<(), TransportError> {
        if evt.new_title.is_empty() {
            return Ok(());
        }
        let Some(mut conv) = self.get_conversation_row(&evt.conversation_id).await? else {
            return Ok(());
        };
        conv.title = Some(evt.new_title.clone());
        conv.updated_at_ms = event_ts_ms;
        self.storage.writer().upsert_conversation(conv).await?;
        self.emit_event(SdkEvent::ConversationUpserted {
            conversation_id: evt.conversation_id.clone(),
        });
        Ok(())
    }
}

fn log_unhandled_conversation_event(conversation_id: &str, event_kind: &str) {
    debug!(
        target: "core_sdk::sync::watermark_sync",
        conversation_id = %conversation_id,
        event_kind = event_kind,
        "ignoring unhandled conversation system_event kind"
    );
}

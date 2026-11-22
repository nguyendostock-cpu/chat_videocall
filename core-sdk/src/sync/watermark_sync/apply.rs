//! Response & live event application for [`WatermarkSyncEngine`] (removals, tombstones,
//! edits, live pushes, message batch upsert, and conversation system events).

use chat_proto::v1 as proto;
use tracing::debug;

use crate::storage::{ConversationMemberRow, SyncStateRow};
use crate::transport::{SdkEvent, TransportError, WsTransport};

use super::WatermarkSyncEngine;
use super::domain::{
    LiveMessageAdvance, META_LAST_EDIT_CURSOR_MS, META_LAST_TOMBSTONE_ID, SyncSummary,
    convert_proto_message, map_proto_member_role, plan_live_message_advance, should_apply_edit,
};

impl WatermarkSyncEngine {
    /// Applies a `SyncWatermarksResponse` into `SQLite` and fetches any required `DeltaBatch` pages.
    pub async fn apply_sync_response<T: WsTransport>(
        &self,
        transport: &T,
        response: proto::SyncWatermarksResponse,
        now_ms: i64,
    ) -> Result<SyncSummary, TransportError> {
        let mut summary = SyncSummary {
            discovered_conversation_ids: response.discovered_conversation_ids,
            ..SyncSummary::default()
        };

        self.apply_removed_conversations(response.removed_conversation_ids, &mut summary)
            .await?;
        self.apply_tombstones(
            &response.tombstones,
            response.server_tombstone_id,
            &mut summary,
        )
        .await?;
        self.apply_offline_edits(
            &response.edited_messages,
            response.server_edit_cursor_ms,
            &mut summary,
        )
        .await?;

        for status in response.statuses {
            self.process_room_status(transport, status, now_ms, &mut summary)
                .await?;
            summary.rooms_synced = summary.rooms_synced.saturating_add(1);
        }

        Ok(summary)
    }

    /// Persists a real-time pushed `MessageItem` (`MessageDeliver`) and returns an optional
    /// `FetchDeltaRangeRequest` if a `seq_id` gap was detected.
    pub async fn apply_live_message(
        &self,
        item: &proto::MessageItem,
        now_ms: i64,
    ) -> Result<Option<proto::FetchDeltaRangeRequest>, TransportError> {
        self.ensure_conversation_exists(&item.conversation_id, item.timeline_epoch, now_ms)
            .await?;
        let prev_state = self
            .storage
            .reader()
            .get_sync_state(&item.conversation_id)
            .await?;
        let _ = self
            .persist_incoming_messages(&item.conversation_id, std::slice::from_ref(item))
            .await?;

        let prev_epoch = prev_state
            .as_ref()
            .and_then(|s| u32::try_from(s.timeline_epoch).ok())
            .unwrap_or(item.timeline_epoch);
        let prev_seq = prev_state
            .as_ref()
            .and_then(|s| u64::try_from(s.local_last_seq).ok())
            .unwrap_or(0);

        match plan_live_message_advance(item, prev_epoch, prev_seq) {
            LiveMessageAdvance::GapDetected(req) => Ok(Some(req)),
            LiveMessageAdvance::AdvanceCursor { new_seq } => {
                self.storage
                    .writer()
                    .upsert_sync_state(SyncStateRow {
                        conversation_id: item.conversation_id.clone(),
                        timeline_epoch: i64::from(item.timeline_epoch),
                        local_last_seq: i64::try_from(new_seq).unwrap_or(i64::MAX),
                        gap_fill_from_seq: None,
                        gap_fill_to_seq: None,
                        sync_status: "IDLE".to_owned(),
                        last_synced_at_ms: now_ms,
                    })
                    .await?;
                Ok(None)
            }
        }
    }

    /// Applies a live `MessageEditedEvent` push frame.
    pub async fn apply_live_edited_event(
        &self,
        evt: &proto::MessageEditedEvent,
    ) -> Result<bool, TransportError> {
        self.apply_edit_to_local(
            &evt.conversation_id,
            &evt.server_msg_id,
            &evt.new_body_text,
            evt.edited_at_ms,
        )
        .await
    }

    /// Applies a live `MessageRevokedEvent` push frame.
    pub async fn apply_live_revoked_event(
        &self,
        evt: &proto::MessageRevokedEvent,
    ) -> Result<bool, TransportError> {
        let Some(ref tombstone) = evt.tombstone else {
            return Ok(false);
        };
        let changed = self
            .storage
            .writer()
            .revoke_message(
                &tombstone.conversation_id,
                &tombstone.server_msg_id,
                tombstone.revoked_at_ms,
            )
            .await?;
        let prev_cursor = self.read_u64_meta(META_LAST_TOMBSTONE_ID).await?;
        if tombstone.tombstone_id > prev_cursor {
            self.storage
                .writer()
                .set_local_meta(META_LAST_TOMBSTONE_ID, tombstone.tombstone_id.to_string())
                .await?;
        }
        self.emit_event(SdkEvent::MessageRevoked {
            conversation_id: tombstone.conversation_id.clone(),
            server_msg_id: tombstone.server_msg_id.clone(),
        });
        Ok(changed)
    }

    pub(super) async fn persist_incoming_messages(
        &self,
        conversation_id: &str,
        items: &[proto::MessageItem],
    ) -> Result<usize, TransportError> {
        if items.is_empty() {
            return Ok(0);
        }

        let existing_client_ids = self
            .lookup_existing_client_ids_by_server_id(conversation_id, items)
            .await?;
        let mut records = Vec::with_capacity(items.len());
        let mut system_events = Vec::new();
        let mut upserted_events = Vec::new();

        for item in items {
            let (record, event) = convert_proto_message(item, &existing_client_ids);
            records.push(record);
            upserted_events.push(event);
            if let Some(ref sys_evt) = item.system_event {
                system_events.push((sys_evt.clone(), item.created_at_ms));
            }
        }

        let persisted = self.storage.writer().upsert_messages_batch(records).await?;
        for ev in upserted_events {
            self.emit_event(ev);
        }
        for (sys_evt, created_at_ms) in system_events {
            self.apply_conversation_event(&sys_evt, created_at_ms)
                .await?;
        }
        Ok(persisted)
    }

    async fn apply_removed_conversations(
        &self,
        removed_ids: Vec<String>,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        for removed_id in removed_ids {
            self.storage
                .writer()
                .delete_conversation(&removed_id)
                .await?;
            summary.conversations_removed = summary.conversations_removed.saturating_add(1);
            self.emit_event(SdkEvent::ConversationRemoved {
                conversation_id: removed_id,
            });
        }
        Ok(())
    }

    async fn apply_tombstones(
        &self,
        tombstones: &[proto::RevocationTombstone],
        server_tombstone_id: u64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        let mut max_tombstone_id = self
            .read_u64_meta(META_LAST_TOMBSTONE_ID)
            .await?
            .max(server_tombstone_id);
        for tombstone in tombstones {
            max_tombstone_id = max_tombstone_id.max(tombstone.tombstone_id);
            let changed = self
                .storage
                .writer()
                .revoke_message(
                    &tombstone.conversation_id,
                    &tombstone.server_msg_id,
                    tombstone.revoked_at_ms,
                )
                .await?;
            if changed {
                summary.tombstones_applied = summary.tombstones_applied.saturating_add(1);
            }
            self.emit_event(SdkEvent::MessageRevoked {
                conversation_id: tombstone.conversation_id.clone(),
                server_msg_id: tombstone.server_msg_id.clone(),
            });
        }
        if max_tombstone_id > 0 {
            self.storage
                .writer()
                .set_local_meta(META_LAST_TOMBSTONE_ID, max_tombstone_id.to_string())
                .await?;
        }
        Ok(())
    }

    async fn apply_offline_edits(
        &self,
        edited_messages: &[proto::MessageItem],
        server_edit_cursor_ms: i64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        for edited in edited_messages {
            let changed = self
                .apply_edit_to_local(
                    &edited.conversation_id,
                    &edited.server_msg_id,
                    &edited.body_text,
                    edited.edited_at_ms,
                )
                .await?;
            if changed {
                summary.edited_applied = summary.edited_applied.saturating_add(1);
            }
        }
        let prev_edit_cursor = self.read_i64_meta(META_LAST_EDIT_CURSOR_MS).await?;
        let next_edit_cursor = prev_edit_cursor.max(server_edit_cursor_ms);
        if next_edit_cursor > prev_edit_cursor {
            self.storage
                .writer()
                .set_local_meta(META_LAST_EDIT_CURSOR_MS, next_edit_cursor.to_string())
                .await?;
        }
        Ok(())
    }

    async fn apply_edit_to_local(
        &self,
        conversation_id: &str,
        server_msg_id: &str,
        new_body_text: &str,
        edited_at_ms: i64,
    ) -> Result<bool, TransportError> {
        let Some(row) = self
            .storage
            .reader()
            .get_message_by_server_id(conversation_id, server_msg_id)
            .await?
        else {
            return Ok(false);
        };
        if !should_apply_edit(&row, edited_at_ms) {
            return Ok(false);
        }
        let changed = self
            .storage
            .writer()
            .edit_message(conversation_id, server_msg_id, new_body_text, edited_at_ms)
            .await?;
        if changed {
            self.emit_event(SdkEvent::MessageUpserted {
                conversation_id: conversation_id.to_owned(),
                client_msg_id: row.client_msg_id,
                server_msg_id: Some(server_msg_id.to_owned()),
                seq_id: row.seq_id.and_then(|s| u64::try_from(s).ok()),
                send_status: row.send_status,
            });
        }
        Ok(changed)
    }

    async fn apply_conversation_event(
        &self,
        evt: &proto::ConversationEvent,
        event_ts_ms: i64,
    ) -> Result<(), TransportError> {
        match evt.event_kind.as_str() {
            "MEMBER_ADDED" | "ROLE_CHANGED" => {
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
                }
                self.emit_event(SdkEvent::ConversationMembersChanged {
                    conversation_id: evt.conversation_id.clone(),
                });
            }
            "MEMBER_REMOVED" => {
                if !evt.target_user_id.is_empty() {
                    self.storage
                        .writer()
                        .remove_conversation_member(&evt.conversation_id, &evt.target_user_id)
                        .await?;
                }
                self.emit_event(SdkEvent::ConversationMembersChanged {
                    conversation_id: evt.conversation_id.clone(),
                });
            }
            "UPDATED" => {
                self.apply_conversation_title_update(evt, event_ts_ms)
                    .await?;
            }
            other => {
                log_unhandled_conversation_event(&evt.conversation_id, other);
            }
        }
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

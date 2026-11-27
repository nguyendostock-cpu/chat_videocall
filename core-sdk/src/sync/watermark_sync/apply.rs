//! Response & live event application for [`WatermarkSyncEngine`] (removals, room deltas,
//! tombstones, edits, live pushes, message batch upsert, and conversation system events).

use std::collections::HashSet;

use chat_proto::v1 as proto;

use crate::storage::{NewMessageRecord, SyncStateRow};
use crate::transport::{SdkEvent, TransportError, WsTransport};

use super::WatermarkSyncEngine;
use super::domain::{
    LiveMessageAdvance, META_LAST_EDIT_CURSOR_MS, META_LAST_TOMBSTONE_ID, SyncSummary,
    convert_proto_message, plan_live_message_advance,
};
use super::edit_decrypt::{
    apply_edit_to_local, apply_offline_edit_item, refresh_affected_rooms,
    refresh_conversation_preview_and_emit,
};
use super::inbound_e2ee::{
    apply_inbound_e2ee_outcome, lookup_existing_message, mark_plaintext_rejected_desync,
    try_reuse_existing_e2ee,
};

pub(super) struct PersistMessagesOutcome {
    pub(super) persisted: usize,
    pub(super) last_record: Option<NewMessageRecord>,
    pub(super) any_existing_server_id: bool,
}

impl WatermarkSyncEngine {
    /// Applies a `SyncWatermarksResponse` into `SQLite` and fetches any required `DeltaBatch` pages.
    ///
    /// Room status deltas run BEFORE `apply_offline_edits` (and `apply_tombstones`) so newly synced
    /// messages exist locally before offline edits/revocations are reconciled (`BLK-W53-01`).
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
        let mut affected_conv_ids: HashSet<String> = HashSet::new();

        self.apply_removed_conversations(response.removed_conversation_ids, &mut summary)
            .await?;
        for status in response.statuses {
            self.process_room_status(transport, status, now_ms, &mut summary)
                .await?;
            summary.rooms_synced = summary.rooms_synced.saturating_add(1);
        }
        self.apply_tombstones(
            &response.tombstones,
            response.server_tombstone_id,
            &mut affected_conv_ids,
            &mut summary,
        )
        .await?;
        self.apply_offline_edits(
            &response.edited_messages,
            response.server_edit_cursor_ms,
            &mut affected_conv_ids,
            &mut summary,
        )
        .await?;

        refresh_affected_rooms(self, &affected_conv_ids).await?;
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
        let outcome = self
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

        let gap_req = match plan_live_message_advance(item, prev_epoch, prev_seq) {
            LiveMessageAdvance::GapDetected(req) => Some(req),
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
                None
            }
        };

        self.update_header_after_live_message(
            item,
            outcome.last_record.as_ref(),
            outcome.any_existing_server_id,
            now_ms,
        )
        .await?;
        Ok(gap_req)
    }

    /// Applies a live `MessageEditedEvent` push frame.
    pub async fn apply_live_edited_event(
        &self,
        evt: &proto::MessageEditedEvent,
    ) -> Result<bool, TransportError> {
        let changed = apply_edit_to_local(
            self,
            &evt.conversation_id,
            &evt.server_msg_id,
            Some(&evt.new_body_text),
            evt.edited_at_ms,
            false,
        )
        .await?;
        if changed {
            refresh_conversation_preview_and_emit(self, &evt.conversation_id).await?;
        }
        Ok(changed)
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
        if changed {
            refresh_conversation_preview_and_emit(self, &tombstone.conversation_id).await?;
        }
        Ok(changed)
    }

    pub(super) async fn persist_incoming_messages(
        &self,
        conversation_id: &str,
        items: &[proto::MessageItem],
    ) -> Result<PersistMessagesOutcome, TransportError> {
        if items.is_empty() {
            return Ok(PersistMessagesOutcome {
                persisted: 0,
                last_record: None,
                any_existing_server_id: false,
            });
        }

        let existing_client_ids = self
            .lookup_existing_client_ids_by_server_id(conversation_id, items)
            .await?;
        let any_existing_server_id = !existing_client_ids.is_empty();
        let is_room_e2ee = match self.e2ee_decryptor.as_ref() {
            Some(d) => d.is_conversation_e2ee_enabled(conversation_id).await,
            None => false,
        };
        let mut records = Vec::with_capacity(items.len());
        let mut system_events = Vec::new();
        let mut upserted_events = Vec::new();

        for item in items {
            let (mut record, mut event) = convert_proto_message(item, &existing_client_ids);
            self.reconcile_inbound_e2ee(
                conversation_id,
                item,
                is_room_e2ee,
                &mut record,
                &mut event,
            )
            .await?;
            records.push(record);
            upserted_events.push(event);
            if let Some(ref sys_evt) = item.system_event {
                system_events.push((sys_evt.clone(), item.created_at_ms));
            }
        }

        let last_record = records.last().cloned();
        let persisted = self.storage.writer().upsert_messages_batch(records).await?;
        for ev in upserted_events {
            self.emit_event(ev);
        }
        for (sys_evt, created_at_ms) in system_events {
            self.apply_conversation_event(&sys_evt, created_at_ms)
                .await?;
        }
        Ok(PersistMessagesOutcome {
            persisted,
            last_record,
            any_existing_server_id,
        })
    }

    async fn reconcile_inbound_e2ee(
        &self,
        conversation_id: &str,
        item: &proto::MessageItem,
        is_room_e2ee: bool,
        record: &mut NewMessageRecord,
        event: &mut SdkEvent,
    ) -> Result<(), TransportError> {
        if item.revoked_at_ms != 0 {
            return Ok(());
        }
        if !item.e2ee_ciphertext.is_empty() {
            let existing = lookup_existing_message(&self.storage, conversation_id, item).await?;
            if let Some(ref ex) = existing
                && try_reuse_existing_e2ee(record, item, ex)
            {
                return Ok(());
            }
            if let Some(ref decryptor) = self.e2ee_decryptor {
                apply_inbound_e2ee_outcome(record, event, decryptor.decrypt_incoming(item).await);
            }
            return Ok(());
        }
        if is_room_e2ee && matches!(record.msg_type.as_str(), "TEXT" | "MEDIA") {
            mark_plaintext_rejected_desync(record, event);
            if let Some(ref decryptor) = self.e2ee_decryptor {
                let msg_id = if item.server_msg_id.is_empty() {
                    record.client_msg_id.as_str()
                } else {
                    item.server_msg_id.as_str()
                };
                decryptor.mark_desync(conversation_id, msg_id);
            }
        }
        Ok(())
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
        affected_conv_ids: &mut HashSet<String>,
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
                affected_conv_ids.insert(tombstone.conversation_id.clone());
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
        affected_conv_ids: &mut HashSet<String>,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        for edited in edited_messages {
            if apply_offline_edit_item(self, edited).await? {
                summary.edited_applied = summary.edited_applied.saturating_add(1);
                affected_conv_ids.insert(edited.conversation_id.clone());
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
}

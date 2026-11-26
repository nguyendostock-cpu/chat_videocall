//! Conversation header synchronization (`last_message_preview`, `last_message_at_ms`,
//! `unread_count`, `server_head_seq`) and reactive [`SdkEvent::ConversationUpserted`] emission.

use std::cmp::Ordering;

use chat_proto::v1 as proto;

use crate::storage::preview::{
    PreviewInput, encode_message_preview, extract_system_event_target_user_id, looks_like_raw_uuid,
};
use crate::storage::preview_backfill::encode_candidate_preview;
use crate::storage::{ConversationRow, NewMessageRecord};
use crate::transport::{SdkEvent, TransportError};

use super::WatermarkSyncEngine;
use super::domain::{build_message_metadata_json, map_proto_msg_type};

struct LiveHeaderUpdate {
    preview: Option<String>,
    is_from_self: bool,
    is_marker_only: bool,
    was_duplicate: bool,
    now_ms: i64,
}

fn apply_message_to_header(
    conv: &mut ConversationRow,
    item: &proto::MessageItem,
    update: LiveHeaderUpdate,
) {
    let old_epoch = u32::try_from(conv.current_epoch.max(1)).unwrap_or(1);
    let old_head_seq = u64::try_from(conv.server_head_seq.max(0)).unwrap_or(0);
    let item_epoch = item.timeline_epoch.max(1);
    let item_seq = item.seq_id;

    let is_newer_seq = match item_epoch.cmp(&old_epoch) {
        Ordering::Greater => true,
        Ordering::Equal => item_seq > old_head_seq,
        Ordering::Less => false,
    };
    let is_same_or_newer_head = match item_epoch.cmp(&old_epoch) {
        Ordering::Greater => true,
        Ordering::Equal => item_seq >= old_head_seq,
        Ordering::Less => false,
    };

    if item_epoch > old_epoch {
        conv.current_epoch = i64::from(item_epoch);
        conv.server_head_seq = i64::try_from(item_seq).unwrap_or(i64::MAX);
        conv.last_read_seq_id = 0;
    } else if item_epoch == old_epoch && item_seq > old_head_seq {
        conv.server_head_seq = i64::try_from(item_seq).unwrap_or(i64::MAX);
    }

    if is_same_or_newer_head {
        let msg_ts = if item.created_at_ms > 0 {
            item.created_at_ms
        } else {
            update.now_ms
        };
        conv.last_message_at_ms = Some(conv.last_message_at_ms.unwrap_or(0).max(msg_ts));
        if update.preview.is_some() {
            conv.last_message_preview = update.preview;
        }
    }

    if update.is_from_self {
        let seq_i64 = i64::try_from(item_seq).unwrap_or(i64::MAX);
        if item_epoch >= old_epoch && seq_i64 > conv.last_read_seq_id {
            conv.last_read_seq_id = seq_i64;
        }
    } else if !update.was_duplicate && is_newer_seq && !update.is_marker_only {
        conv.unread_count = conv.unread_count.saturating_add(1);
    }
    conv.updated_at_ms = update.now_ms;
}

impl WatermarkSyncEngine {
    pub(super) async fn update_header_after_live_message(
        &self,
        item: &proto::MessageItem,
        record: Option<&NewMessageRecord>,
        was_duplicate: bool,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        let Some(mut conv) = self.get_conversation_row(&item.conversation_id).await? else {
            return Ok(());
        };
        let current_uid = self.current_user_id_snapshot();
        let preview = self
            .encode_live_preview(item, record, current_uid.as_deref())
            .await?;
        let is_from_self = current_uid
            .as_deref()
            .is_some_and(|me| !item.sender_id.is_empty() && me == item.sender_id);
        let msg_type = record.map_or_else(|| map_proto_msg_type(item.msg_type), |r| &r.msg_type);
        let is_marker_only = matches!(msg_type, "SYSTEM_SYNC_GAP" | "SYSTEM_EPOCH_RESET");

        apply_message_to_header(
            &mut conv,
            item,
            LiveHeaderUpdate {
                preview,
                is_from_self,
                is_marker_only,
                was_duplicate,
                now_ms,
            },
        );

        self.storage.writer().upsert_conversation(conv).await?;
        self.emit_event(SdkEvent::ConversationUpserted {
            conversation_id: item.conversation_id.clone(),
        });
        Ok(())
    }

    pub(super) async fn refresh_preview_from_latest_stored(
        &self,
        conv: &mut ConversationRow,
    ) -> Result<(), TransportError> {
        let Some(latest) = self.get_latest_room_message_row(&conv.id).await? else {
            conv.last_message_preview = None;
            return Ok(());
        };
        if latest.created_at_ms > conv.last_message_at_ms.unwrap_or(0) {
            conv.last_message_at_ms = Some(latest.created_at_ms);
        }
        let current_uid = self.current_user_id_snapshot();
        conv.last_message_preview = encode_candidate_preview(&latest, current_uid.as_deref());
        Ok(())
    }

    async fn encode_live_preview(
        &self,
        item: &proto::MessageItem,
        record: Option<&NewMessageRecord>,
        current_user_id: Option<&str>,
    ) -> Result<Option<String>, TransportError> {
        let fallback_meta;
        let (msg_type, body_text, metadata_json, sender_id, revoked) = if let Some(r) = record {
            (
                r.msg_type.as_str(),
                r.body_text.as_deref(),
                r.metadata_json.as_str(),
                r.sender_id.as_str(),
                r.revoked_at_ms.is_some(),
            )
        } else {
            fallback_meta = build_message_metadata_json(item);
            let body = (!item.body_text.is_empty()).then_some(item.body_text.as_str());
            (
                map_proto_msg_type(item.msg_type),
                body,
                fallback_meta.as_str(),
                item.sender_id.as_str(),
                item.revoked_at_ms > 0,
            )
        };

        let target_display_name = if msg_type == "SYSTEM_GROUP" {
            self.lookup_target_display_name(metadata_json).await?
        } else {
            None
        };

        Ok(encode_message_preview(&PreviewInput {
            msg_type,
            body_text,
            metadata_json: Some(metadata_json),
            sender_id: Some(sender_id),
            current_user_id,
            revoked,
            media_mime_fallback: None,
            media_file_name_fallback: None,
            target_display_name: target_display_name.as_deref(),
        }))
    }

    async fn lookup_target_display_name(
        &self,
        metadata_json: &str,
    ) -> Result<Option<String>, TransportError> {
        let Some(target_uid) = extract_system_event_target_user_id(metadata_json) else {
            return Ok(None);
        };
        let cached = self.storage.reader().get_user_cache(&target_uid).await?;
        Ok(cached
            .map(|u| u.display_name.trim().to_owned())
            .filter(|name| !name.is_empty() && !looks_like_raw_uuid(name)))
    }
}

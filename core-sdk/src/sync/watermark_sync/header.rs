//! Conversation header synchronization (`last_message_preview`, `last_message_at_ms`,
//! `unread_count`, `server_head_seq`) and reactive [`SdkEvent::ConversationUpserted`] emission.

use std::cmp::Ordering;

use chat_proto::v1 as proto;

use crate::storage::{ConversationRow, NewMessageRecord};
use crate::transport::{SdkEvent, TransportError};

use super::WatermarkSyncEngine;

const MAX_PREVIEW_CHARS: usize = 120;

/// Builds a concise single-line preview string suitable for the conversation list tile.
#[must_use]
pub(crate) fn build_message_preview(
    msg_type: &str,
    body_text: Option<&str>,
    revoked: bool,
) -> Option<String> {
    if revoked {
        return Some("Tin nhắn đã bị thu hồi".to_owned());
    }
    if let Some(raw) = body_text {
        let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            return Some(truncate_chars(&collapsed, MAX_PREVIEW_CHARS));
        }
    }
    match msg_type {
        "MEDIA" => Some("[Tệp đính kèm]".to_owned()),
        "CALL_EVENT" => Some("[Cuộc gọi]".to_owned()),
        "SYSTEM_GROUP" => Some("[Thông báo nhóm]".to_owned()),
        _ => None,
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0_usize;
    for ch in text.chars() {
        if count >= max_chars {
            out.push('…');
            return out;
        }
        out.push(ch);
        count = count.saturating_add(1);
    }
    out
}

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
        let preview = record.map_or_else(
            || build_message_preview("TEXT", Some(&item.body_text), item.revoked_at_ms > 0),
            |r| {
                build_message_preview(
                    &r.msg_type,
                    r.body_text.as_deref(),
                    r.revoked_at_ms.is_some(),
                )
            },
        );
        let is_from_self = self
            .current_user_id_snapshot()
            .is_some_and(|me| !item.sender_id.is_empty() && me == item.sender_id);
        let is_marker_only = matches!(
            record.map(|r| r.msg_type.as_str()),
            Some("SYSTEM_SYNC_GAP" | "SYSTEM_EPOCH_RESET")
        );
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
            return Ok(());
        };
        if latest.created_at_ms > conv.last_message_at_ms.unwrap_or(0) {
            conv.last_message_at_ms = Some(latest.created_at_ms);
        }
        let preview = build_message_preview(
            &latest.msg_type,
            latest.body_text.as_deref(),
            latest.revoked_at_ms.is_some(),
        );
        if preview.is_some() {
            conv.last_message_preview = preview;
        }
        Ok(())
    }
}

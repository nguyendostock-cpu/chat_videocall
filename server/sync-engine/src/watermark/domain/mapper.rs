//! Pure Protobuf projection mappers for watermark messages & tombstones (0% SQL, 0% Clock).

use std::collections::HashMap;

use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

use super::super::types::{StoredMessageRow, StoredTombstoneRow};
use crate::seq_allocator::MessageKind;

/// Converts a database [`StoredMessageRow`] into a wire [`proto::MessageItem`].
pub fn stored_row_to_proto_message(row: &StoredMessageRow) -> Result<proto::MessageItem, AppError> {
    let kind = MessageKind::from_db_str(&row.msg_type)?;
    let timeline_epoch = u32::try_from(row.timeline_epoch).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
    })?;
    let seq_id = u64::try_from(row.seq_id)
        .map_err(|_| AppError::Internal(Box::new(std::io::Error::other("negative seq_id"))))?;

    let is_revoked = row.revoked_at.is_some();
    let media = (!is_revoked).then(|| build_media_metadata(row)).flatten();
    let system_event = (kind == MessageKind::SystemGroup)
        .then(|| parse_system_event(row, timeline_epoch, seq_id))
        .flatten();

    Ok(proto::MessageItem {
        server_msg_id: row.server_msg_id.to_string(),
        client_msg_id: row.client_msg_id.to_string(),
        conversation_id: row.conversation_id.to_string(),
        timeline_epoch,
        seq_id,
        sender_id: row.sender_id.to_string(),
        msg_type: kind.to_proto() as i32,
        body_text: if is_revoked {
            String::new()
        } else {
            row.body_text.clone().unwrap_or_default()
        },
        media,
        reply_to_msg_id: row
            .reply_to_msg_id
            .map_or_else(String::new, |id| id.to_string()),
        created_at_ms: row.created_at.timestamp_millis(),
        edited_at_ms: row.edited_at.map_or(0, |ts| ts.timestamp_millis()),
        revoked_at_ms: row.revoked_at.map_or(0, |ts| ts.timestamp_millis()),
        e2ee_ciphertext: if is_revoked {
            Vec::new()
        } else {
            row.e2ee_ciphertext.clone().unwrap_or_default()
        },
        system_event,
    })
}

pub(in crate::watermark) fn stored_tombstone_to_proto(
    row: &StoredTombstoneRow,
) -> Result<proto::RevocationTombstone, AppError> {
    let timeline_epoch = u32::try_from(row.timeline_epoch).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
    })?;
    let seq_id = u64::try_from(row.seq_id)
        .map_err(|_| AppError::Internal(Box::new(std::io::Error::other("negative seq_id"))))?;
    let tombstone_id = u64::try_from(row.id).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other("negative tombstone id")))
    })?;
    Ok(proto::RevocationTombstone {
        conversation_id: row.conversation_id.to_string(),
        server_msg_id: row.server_msg_id.to_string(),
        timeline_epoch,
        seq_id,
        revoked_by: row.revoked_by.map_or_else(String::new, |id| id.to_string()),
        revoked_at_ms: row.revoked_at.timestamp_millis(),
        tombstone_id,
    })
}

pub(in crate::watermark) fn group_messages_by_conv(
    rows: &[StoredMessageRow],
) -> Result<HashMap<Uuid, Vec<proto::MessageItem>>, AppError> {
    let mut grouped: HashMap<Uuid, Vec<proto::MessageItem>> = HashMap::new();
    for row in rows {
        let item = stored_row_to_proto_message(row)?;
        grouped.entry(row.conversation_id).or_default().push(item);
    }
    Ok(grouped)
}

fn build_media_metadata(row: &StoredMessageRow) -> Option<proto::MediaMetadata> {
    row.media_id.map(|media_id| proto::MediaMetadata {
        media_id: media_id.to_string(),
        file_name: row.media_file_name.clone().unwrap_or_default(),
        mime_type: row.media_mime_type.clone().unwrap_or_default(),
        size_bytes: row
            .media_size_bytes
            .and_then(|v| u64::try_from(v).ok())
            .unwrap_or(0),
        width: row
            .media_width
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0),
        height: row
            .media_height
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0),
        has_thumbnail: row.media_has_thumbnail.unwrap_or(false),
    })
}

fn parse_system_event(
    row: &StoredMessageRow,
    timeline_epoch: u32,
    seq_id: u64,
) -> Option<proto::ConversationEvent> {
    let parsed: serde_json::Value = serde_json::from_str(&row.metadata_json).ok()?;
    let event_kind = parsed.get("event_kind")?.as_str()?.to_owned();
    let actor_user_id = parsed
        .get("actor_user_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let target_user_id = parsed
        .get("target_user_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let new_title = parsed
        .get("new_title")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let new_role = match parsed.get("new_role").and_then(serde_json::Value::as_str) {
        Some("OWNER") => proto::MemberRole::Owner as i32,
        Some("ADMIN") => proto::MemberRole::Admin as i32,
        Some("MEMBER") => proto::MemberRole::Member as i32,
        _ => proto::MemberRole::Unspecified as i32,
    };
    Some(proto::ConversationEvent {
        conversation_id: row.conversation_id.to_string(),
        event_kind,
        actor_user_id,
        target_user_id,
        new_role,
        new_title,
        timeline_epoch,
        seq_id,
    })
}

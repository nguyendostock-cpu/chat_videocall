//! Media ownership validation and `proto::MessageItem` mapping for WebSocket sends.

use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_sync_engine::group_fanout::GroupFanoutStore;
use chat_sync_engine::seq_allocator::{AllocateMessageInput, AllocatedMessage, SeqStore};
use chat_sync_engine::tombstone::TombstoneStore;
use chat_sync_engine::watermark::WatermarkStore;

use crate::modules::media::{MediaObjectRecord, MediaUsageScope};

use super::GatewayWsDeps;

pub(super) async fn validate_message_media<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    sender_id: Uuid,
    conversation_id: Uuid,
    media_id: Option<Uuid>,
) -> Result<Option<MediaObjectRecord>, AppError>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    let Some(id) = media_id else {
        return Ok(None);
    };
    let record = deps
        .media
        .get_media_object(id)
        .await?
        .ok_or(AppError::NotFound)?;

    let scope_matches = record.usage_scope == MediaUsageScope::Message.as_db_str();
    let owner_matches = record.uploader_id == sender_id;
    let conv_matches = record.conversation_id == Some(conversation_id);
    if !scope_matches || !owner_matches || !conv_matches {
        return Err(AppError::Forbidden);
    }
    if record.status != "READY" {
        return Err(AppError::Conflict {
            message: "media upload is not completed".to_owned(),
        });
    }
    Ok(Some(record))
}

pub(super) fn build_message_item(
    input: &AllocateMessageInput,
    allocated: &AllocatedMessage,
    req: &proto::SendMessageRequest,
    media: Option<&MediaObjectRecord>,
) -> proto::MessageItem {
    proto::MessageItem {
        server_msg_id: allocated.server_msg_id.to_string(),
        client_msg_id: allocated.client_msg_id.to_string(),
        conversation_id: allocated.conversation_id.to_string(),
        timeline_epoch: allocated.timeline_epoch,
        seq_id: allocated.seq_id,
        sender_id: input.sender_id.to_string(),
        msg_type: input.msg_type.to_proto() as i32,
        body_text: input.body_text.clone().unwrap_or_default(),
        media: media.map(build_media_metadata),
        reply_to_msg_id: input
            .reply_to_msg_id
            .map_or_else(String::new, |id| id.to_string()),
        created_at_ms: allocated.created_at.timestamp_millis(),
        edited_at_ms: 0,
        revoked_at_ms: 0,
        e2ee_ciphertext: req.e2ee_ciphertext.clone(),
        system_event: None,
    }
}

pub(super) fn build_media_metadata(record: &MediaObjectRecord) -> proto::MediaMetadata {
    let raw_size = record
        .actual_size_bytes
        .unwrap_or(record.declared_size_bytes);
    let (file_name, mime_type, width, height) = if record.is_encrypted {
        (
            "encrypted.bin".to_owned(),
            "application/octet-stream".to_owned(),
            0,
            0,
        )
    } else {
        (
            record.file_name.clone(),
            record.detected_mime.clone().unwrap_or_default(),
            record
                .width
                .and_then(|w| u32::try_from(w).ok())
                .unwrap_or(0),
            record
                .height
                .and_then(|h| u32::try_from(h).ok())
                .unwrap_or(0),
        )
    };
    proto::MediaMetadata {
        media_id: record.id.to_string(),
        file_name,
        mime_type,
        size_bytes: u64::try_from(raw_size).unwrap_or(0),
        width,
        height,
        has_thumbnail: record.thumbnail_object_key.is_some(),
    }
}

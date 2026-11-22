//! Messaging, watermark sync, edit/revoke tombstone, read-ack & typing command handlers (`WP-09`).

use std::sync::Arc;

use tokio::sync::Semaphore;
use tracing::warn;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::group_fanout::GroupFanoutStore;
use chat_sync_engine::seq_allocator::{AllocateMessageInput, AllocatedMessage, SeqStore};
use chat_sync_engine::tombstone::{EditMessageInput, RevokeMessageInput, TombstoneStore};
use chat_sync_engine::watermark::WatermarkStore;

use crate::middleware::RateLimitBucket;
use crate::modules::media::{MediaObjectRecord, MediaUsageScope};
use crate::ws::{AuthenticatedSession, FramePriority};

use super::GatewayWsDeps;

pub(super) async fn handle_send_message<Sq, Wm, Tb, F>(
    deps: &Arc<GatewayWsDeps<Sq, Wm, Tb, F>>,
    fanout_semaphore: &Arc<Semaphore>,
    session: &AuthenticatedSession,
    req: proto::SendMessageRequest,
) -> Result<Option<proto::WirePayload>, AppError>
where
    Sq: SeqStore + 'static,
    Wm: WatermarkStore + 'static,
    Tb: TombstoneStore + 'static,
    F: GroupFanoutStore + 'static,
{
    deps.rate_limiter
        .check_user(RateLimitBucket::WsSendMessageUser, session.user_id)?;
    let input = AllocateMessageInput::from_proto(session.user_id, &req)?;

    ensure_direct_room_not_blocked(deps, session.user_id, input.conversation_id).await?;
    let validated_media =
        validate_message_media(deps, session.user_id, input.conversation_id, input.media_id)
            .await?;

    let allocated = deps.seq_allocator.allocate_message(&input).await?;
    if !allocated.is_duplicate {
        let item = build_message_item(&input, &allocated, &req, validated_media.as_ref());
        spawn_post_commit_fanout(deps, fanout_semaphore, &allocated, item);
    }

    Ok(Some(proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageAck(allocated.to_proto_ack())),
    }))
}

async fn ensure_direct_room_not_blocked<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    sender_id: Uuid,
    conversation_id: Uuid,
) -> Result<(), AppError>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    deps.conversations
        .check_send_permission(sender_id, conversation_id)
        .await
}

fn spawn_post_commit_fanout<Sq, Wm, Tb, F>(
    deps: &Arc<GatewayWsDeps<Sq, Wm, Tb, F>>,
    fanout_semaphore: &Arc<Semaphore>,
    allocated: &AllocatedMessage,
    item: proto::MessageItem,
) where
    Sq: SeqStore + 'static,
    Wm: WatermarkStore + 'static,
    Tb: TombstoneStore + 'static,
    F: GroupFanoutStore + 'static,
{
    let in_flight = deps.hub.track_in_flight();
    let deps = Arc::clone(deps);
    let semaphore = Arc::clone(fanout_semaphore);
    let conversation_id = allocated.conversation_id;
    let seq_id = allocated.seq_id;
    let update_sender_cursor = !deps.seq_allocator.advances_sender_read_cursor_on_write();

    tokio::spawn(async move {
        let _in_flight_guard = in_flight;
        let Ok(_permit) = semaphore.acquire_owned().await else {
            return;
        };
        if let Err(err) = deps
            .group_fanout
            .fanout_message_with_options(&item, update_sender_cursor)
            .await
        {
            warn!(
                service = "gateway",
                conversation_id = %conversation_id,
                seq_id,
                error_code = err.error_code().as_str(),
                "post-commit fanout failed; recipients will recover via watermark sync"
            );
        }
    });
}

pub(super) async fn handle_edit_message<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    session: &AuthenticatedSession,
    req: proto::EditMessageRequest,
) -> Result<Option<proto::WirePayload>, AppError>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    let input = EditMessageInput::from_proto(&req)?;
    let outcome = deps.tombstone.edit_message(session.user_id, &input).await?;

    let member_ids =
        fetch_member_ids_best_effort(deps, session.user_id, input.conversation_id).await;
    let event = proto::WirePayload {
        body: Some(wire_payload::Body::MessageEditedEvent(
            outcome.to_proto_event(),
        )),
    };
    let _ = deps
        .hub
        .broadcast_to_users(&member_ids, &event, FramePriority::Normal);

    Ok(Some(proto::WirePayload {
        body: Some(wire_payload::Body::EditMessageAck(outcome.to_proto_ack())),
    }))
}

pub(super) async fn handle_revoke_message<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    session: &AuthenticatedSession,
    req: proto::RevokeMessageRequest,
) -> Result<Option<proto::WirePayload>, AppError>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    let input = RevokeMessageInput::from_proto(&req)?;
    let outcome = deps
        .tombstone
        .revoke_message(session.user_id, &input)
        .await?;

    let member_ids =
        fetch_member_ids_best_effort(deps, session.user_id, input.conversation_id).await;
    let event = proto::WirePayload {
        body: Some(wire_payload::Body::MessageRevokedEvent(
            proto::MessageRevokedEvent {
                tombstone: Some(outcome.tombstone.clone()),
            },
        )),
    };
    let _ = deps
        .hub
        .broadcast_to_users(&member_ids, &event, FramePriority::Normal);

    Ok(Some(proto::WirePayload {
        body: Some(wire_payload::Body::RevokeMessageAck(outcome.to_proto_ack())),
    }))
}

pub(super) async fn handle_sync_watermarks<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    session: &AuthenticatedSession,
    req: proto::SyncWatermarksRequest,
) -> Result<Option<proto::WirePayload>, AppError>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    let resp = deps
        .watermark
        .sync_watermarks(session.user_id, &req)
        .await?;
    Ok(Some(proto::WirePayload {
        body: Some(wire_payload::Body::SyncWatermarksResponse(resp)),
    }))
}

pub(super) async fn handle_fetch_delta_range<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    session: &AuthenticatedSession,
    req: proto::FetchDeltaRangeRequest,
) -> Result<Option<proto::WirePayload>, AppError>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    let batch = deps
        .watermark
        .fetch_delta_range(session.user_id, &req)
        .await?;
    Ok(Some(proto::WirePayload {
        body: Some(wire_payload::Body::DeltaBatch(batch)),
    }))
}

pub(super) async fn handle_batch_read_ack<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    session: &AuthenticatedSession,
    req: proto::BatchReadAck,
) -> Result<Option<proto::WirePayload>, AppError>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    let _updated = deps.watermark.batch_read_ack(session.user_id, &req).await?;
    for cursor in &req.cursors {
        let Ok(conv_id) = Uuid::parse_str(&cursor.conversation_id) else {
            continue;
        };
        let members = fetch_member_ids_best_effort(deps, session.user_id, conv_id).await;
        let broadcast = proto::WirePayload {
            body: Some(wire_payload::Body::ReadReceiptBroadcast(
                proto::ReadReceiptBroadcast {
                    conversation_id: cursor.conversation_id.clone(),
                    user_id: session.user_id.to_string(),
                    timeline_epoch: cursor.timeline_epoch,
                    last_read_seq_id: cursor.last_read_seq_id,
                },
            )),
        };
        let _ = deps
            .hub
            .broadcast_to_users(&members, &broadcast, FramePriority::Normal);
    }
    Ok(None)
}

pub(super) async fn handle_typing_indicator<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    session: &AuthenticatedSession,
    req: proto::TypingIndicator,
) -> Result<Option<proto::WirePayload>, AppError>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    let conv_id = Uuid::parse_str(&req.conversation_id).map_err(|_| AppError::InvalidInput {
        message: "invalid conversation_id UUID".to_owned(),
    })?;
    let member_ids = deps
        .conversations
        .list_member_ids(session.user_id, conv_id)
        .await?;
    let peers: Vec<Uuid> = member_ids
        .into_iter()
        .filter(|&uid| uid != session.user_id)
        .collect();
    let broadcast = proto::WirePayload {
        body: Some(wire_payload::Body::TypingIndicator(
            proto::TypingIndicator {
                conversation_id: conv_id.to_string(),
                user_id: session.user_id.to_string(),
                is_typing: req.is_typing,
            },
        )),
    };
    let _ = deps
        .hub
        .broadcast_to_users(&peers, &broadcast, FramePriority::DroppableTyping);
    Ok(None)
}

async fn fetch_member_ids_best_effort<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    actor_user_id: Uuid,
    conversation_id: Uuid,
) -> Vec<Uuid>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    deps.conversations
        .list_member_ids(actor_user_id, conversation_id)
        .await
        .unwrap_or_default()
}

async fn validate_message_media<Sq, Wm, Tb, F>(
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

fn build_message_item(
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

fn build_media_metadata(record: &MediaObjectRecord) -> proto::MediaMetadata {
    let raw_size = record
        .actual_size_bytes
        .unwrap_or(record.declared_size_bytes);
    proto::MediaMetadata {
        media_id: record.id.to_string(),
        file_name: record.file_name.clone(),
        mime_type: record.detected_mime.clone().unwrap_or_default(),
        size_bytes: u64::try_from(raw_size).unwrap_or(0),
        width: record
            .width
            .and_then(|w| u32::try_from(w).ok())
            .unwrap_or(0),
        height: record
            .height
            .and_then(|h| u32::try_from(h).ok())
            .unwrap_or(0),
        has_thumbnail: record.thumbnail_object_key.is_some(),
    }
}

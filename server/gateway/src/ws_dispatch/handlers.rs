//! Messaging, watermark sync, edit/revoke tombstone, read-ack & typing command handlers (`WP-09`).

use std::sync::Arc;

use tokio::sync::Semaphore;
use tracing::{debug, warn};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::group_fanout::GroupFanoutStore;
use chat_sync_engine::seq_allocator::{
    AllocateMessageInput, AllocatedMessage, MessageKind, SeqStore,
};
use chat_sync_engine::tombstone::{EditMessageInput, RevokeMessageInput, TombstoneStore};
use chat_sync_engine::watermark::WatermarkStore;

use crate::middleware::RateLimitBucket;
use crate::modules::e2ee::validate_e2ee_message_constraints;
use crate::ws::{AuthenticatedSession, FramePriority};

use super::GatewayWsDeps;
use super::e2ee_send::handle_send_e2ee_message;
use super::media_mapper::{build_message_item, validate_message_media};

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

    if !req.e2ee_ciphertext.is_empty() {
        return handle_send_e2ee_message(deps, fanout_semaphore, session, req).await;
    }

    let input = AllocateMessageInput::from_proto(session.user_id, &req)?;
    if let Some(ref e2ee) = deps.e2ee {
        let conv_state = e2ee
            .get_conversation_e2ee_state(input.conversation_id)
            .await?;
        if conv_state.e2ee_enabled
            && matches!(input.msg_type, MessageKind::Text | MessageKind::Media)
        {
            return Err(AppError::InvalidInput {
                message:
                    "e2ee_ciphertext is required for TEXT and MEDIA messages in an E2EE conversation"
                        .to_owned(),
            });
        }
        validate_e2ee_message_constraints(
            conv_state.e2ee_enabled,
            input.body_text.as_deref().unwrap_or(""),
            &[],
        )?;
    }

    ensure_direct_room_not_blocked(deps, session.user_id, input.conversation_id).await?;
    let validated_media =
        validate_message_media(deps, session.user_id, input.conversation_id, input.media_id)
            .await?;
    if validated_media.as_ref().is_some_and(|r| r.is_encrypted) {
        return Err(AppError::InvalidInput {
            message: "encrypted media object requires e2ee_ciphertext".to_owned(),
        });
    }

    let allocated = deps.seq_allocator.allocate_message(&input).await?;
    if !allocated.is_duplicate {
        let item = build_message_item(&input, &allocated, &req, validated_media.as_ref());
        spawn_post_commit_fanout(deps, fanout_semaphore, &allocated, item);
    }

    Ok(Some(proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageAck(allocated.to_proto_ack())),
    }))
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
    let delivered = deps
        .hub
        .broadcast_to_users(&member_ids, &event, FramePriority::Normal);
    debug!(
        service = "gateway",
        conversation_id = %input.conversation_id,
        delivered,
        "broadcasted MessageEditedEvent"
    );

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
    let delivered = deps
        .hub
        .broadcast_to_users(&member_ids, &event, FramePriority::Normal);
    debug!(
        service = "gateway",
        conversation_id = %input.conversation_id,
        delivered,
        "broadcasted MessageRevokedEvent"
    );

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
    let updated = deps.watermark.batch_read_ack(session.user_id, &req).await?;
    debug!(
        service = "gateway",
        user_id = %session.user_id,
        updated,
        "persisted BatchReadAck cursors"
    );
    for cursor in &req.cursors {
        broadcast_read_receipt_cursor(deps, session.user_id, cursor).await;
    }
    Ok(None)
}

async fn broadcast_read_receipt_cursor<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    user_id: Uuid,
    cursor: &proto::ReadCursor,
) where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    let Ok(conv_id) = Uuid::parse_str(&cursor.conversation_id) else {
        return;
    };
    let members = fetch_member_ids_best_effort(deps, user_id, conv_id).await;
    let broadcast = proto::WirePayload {
        body: Some(wire_payload::Body::ReadReceiptBroadcast(
            proto::ReadReceiptBroadcast {
                conversation_id: cursor.conversation_id.clone(),
                user_id: user_id.to_string(),
                timeline_epoch: cursor.timeline_epoch,
                last_read_seq_id: cursor.last_read_seq_id,
            },
        )),
    };
    // Delivered session count is informational; offline members catch up via watermark sync.
    let _delivered = deps
        .hub
        .broadcast_to_users(&members, &broadcast, FramePriority::Normal);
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
    let delivered = deps
        .hub
        .broadcast_to_users(&peers, &broadcast, FramePriority::DroppableTyping);
    debug!(
        service = "gateway",
        conversation_id = %conv_id,
        delivered,
        "broadcasted TypingIndicator"
    );
    Ok(None)
}

pub(super) async fn ensure_direct_room_not_blocked<Sq, Wm, Tb, F>(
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

pub(super) fn spawn_post_commit_fanout<Sq, Wm, Tb, F>(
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

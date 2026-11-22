//! Messaging, watermark sync, edit/revoke tombstone, read-ack & typing command handlers (`WP-09`).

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
use crate::modules::blocks::assert_direct_message_allowed;
use crate::modules::conversations::ConversationTypeDto;
use crate::ws::{AuthenticatedSession, FramePriority};

use super::GatewayWsDeps;

pub(super) async fn handle_send_message<Sq, Wm, Tb, F>(
    deps: &GatewayWsDeps<Sq, Wm, Tb, F>,
    session: &AuthenticatedSession,
    req: proto::SendMessageRequest,
) -> Result<Option<proto::WirePayload>, AppError>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    deps.rate_limiter
        .check_user(RateLimitBucket::GeneralUser, session.user_id)?;
    let input = AllocateMessageInput::from_proto(session.user_id, &req)?;

    let detail = deps
        .conversations
        .get_detail(session.user_id, input.conversation_id)
        .await?;
    if detail.conv_type == ConversationTypeDto::Direct
        && let Some(peer) = detail.members.iter().find(|m| m.user_id != session.user_id)
    {
        assert_direct_message_allowed(deps.block_checker.as_ref(), session.user_id, peer.user_id)
            .await?;
    }

    let allocated = deps.seq_allocator.allocate_message(&input).await?;
    if !allocated.is_duplicate {
        let item = build_message_item(&input, &allocated, &req);
        if let Err(err) = deps.group_fanout.fanout_message(&item).await {
            warn!(
                service = "gateway",
                conversation_id = %allocated.conversation_id,
                seq_id = allocated.seq_id,
                error_code = err.error_code().as_str(),
                "post-commit fanout failed; recipients will recover via watermark sync"
            );
        }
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
    let detail = deps
        .conversations
        .get_detail(session.user_id, conv_id)
        .await?;
    let peers: Vec<Uuid> = detail
        .members
        .iter()
        .map(|m| m.user_id)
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
    match deps
        .conversations
        .get_detail(actor_user_id, conversation_id)
        .await
    {
        Ok(detail) => detail.members.into_iter().map(|m| m.user_id).collect(),
        Err(_) => Vec::new(),
    }
}

fn build_message_item(
    input: &AllocateMessageInput,
    allocated: &AllocatedMessage,
    req: &proto::SendMessageRequest,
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
        media: input.media_id.map(|id| proto::MediaMetadata {
            media_id: id.to_string(),
            ..proto::MediaMetadata::default()
        }),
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

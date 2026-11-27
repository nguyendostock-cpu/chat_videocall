//! E2EE ciphertext `SendMessageRequest` validation, atomic allocation & fanout (`US-033`, `WP-37`).

use std::sync::Arc;

use chrono::Duration;
use tokio::sync::Semaphore;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::group_fanout::GroupFanoutStore;
use chat_sync_engine::seq_allocator::{AllocatedMessage, MessageKind, SeqStore};
use chat_sync_engine::tombstone::TombstoneStore;
use chat_sync_engine::watermark::WatermarkStore;

use crate::modules::e2ee::{AllocateE2eeMessageInput, validate_e2ee_message_constraints};
use crate::ws::AuthenticatedSession;

use super::GatewayWsDeps;
use super::handlers::{ensure_direct_room_not_blocked, spawn_post_commit_fanout};
use super::media_mapper::{build_media_metadata, validate_message_media};

const DEFAULT_E2EE_MSG_TTL_DAYS: i64 = 30;

/// Handles a `SendMessageRequest` carrying non-empty `e2ee_ciphertext`:
/// rejects non-empty `body_text` (`400`) and payloads `> 32_768` bytes (`413`),
/// atomically persists into `messages.e2ee_ciphertext` (`body_text = NULL`),
/// and fans out the ciphertext envelope without inspecting plaintext.
pub(super) async fn handle_send_e2ee_message<Sq, Wm, Tb, F>(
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
    validate_e2ee_message_constraints(true, &req.body_text, &req.e2ee_ciphertext)?;

    let (conversation_id, client_msg_id, media_id, msg_kind) = parse_e2ee_send_request(&req)?;

    ensure_direct_room_not_blocked(deps, session.user_id, conversation_id).await?;
    let validated_media =
        validate_message_media(deps, session.user_id, conversation_id, media_id).await?;
    if validated_media.as_ref().is_some_and(|r| !r.is_encrypted) {
        return Err(AppError::InvalidInput {
            message: "E2EE media message requires an encrypted media object (is_encrypted=true)"
                .to_owned(),
        });
    }

    let e2ee_repo = deps.e2ee.as_ref().ok_or(AppError::ExternalUnavailable {
        service: "e2ee_repository",
    })?;
    let now = deps.clock.now_utc();
    let expires_at = now + Duration::days(DEFAULT_E2EE_MSG_TTL_DAYS);

    let res = e2ee_repo
        .allocate_e2ee_message(&AllocateE2eeMessageInput {
            conversation_id,
            sender_user_id: session.user_id,
            sender_device_id: session.device_id,
            client_msg_id,
            msg_type: msg_kind.as_db_str().to_owned(),
            e2ee_ciphertext: req.e2ee_ciphertext.clone(),
            reply_to_seq_id: None,
            media_id,
            now,
            expires_at,
        })
        .await?;

    let allocated = AllocatedMessage {
        conversation_id,
        client_msg_id,
        server_msg_id: res.server_msg_id,
        timeline_epoch: u32::try_from(res.timeline_epoch).unwrap_or(1),
        seq_id: u64::try_from(res.seq_id).unwrap_or(0),
        created_at: res.created_at,
        is_duplicate: res.deduplicated,
    };

    if !allocated.is_duplicate {
        let item = build_e2ee_message_item(
            &allocated,
            session.user_id,
            msg_kind,
            validated_media.as_ref(),
            req,
        );
        spawn_post_commit_fanout(deps, fanout_semaphore, &allocated, item);
    }

    Ok(Some(proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageAck(allocated.to_proto_ack())),
    }))
}

fn build_e2ee_message_item(
    allocated: &AllocatedMessage,
    sender_user_id: Uuid,
    msg_kind: MessageKind,
    validated_media: Option<&crate::modules::media::MediaObjectRecord>,
    req: proto::SendMessageRequest,
) -> proto::MessageItem {
    proto::MessageItem {
        server_msg_id: allocated.server_msg_id.to_string(),
        client_msg_id: allocated.client_msg_id.to_string(),
        conversation_id: allocated.conversation_id.to_string(),
        timeline_epoch: allocated.timeline_epoch,
        seq_id: allocated.seq_id,
        sender_id: sender_user_id.to_string(),
        msg_type: msg_kind.to_proto() as i32,
        body_text: String::new(),
        media: validated_media.map(build_media_metadata),
        reply_to_msg_id: req.reply_to_msg_id,
        created_at_ms: allocated.created_at.timestamp_millis(),
        edited_at_ms: 0,
        revoked_at_ms: 0,
        e2ee_ciphertext: req.e2ee_ciphertext,
        system_event: None,
    }
}

fn parse_e2ee_send_request(
    req: &proto::SendMessageRequest,
) -> Result<(Uuid, Uuid, Option<Uuid>, MessageKind), AppError> {
    let conversation_id = parse_uuid(&req.conversation_id, "conversation_id")?;
    let client_msg_id = parse_uuid(&req.client_msg_id, "client_msg_id")?;
    let media_id = parse_optional_uuid(&req.media_id, "media_id")?;
    let proto_type =
        proto::MessageType::try_from(req.msg_type).unwrap_or(proto::MessageType::Unspecified);
    let msg_kind = MessageKind::from_proto(proto_type)?;
    if msg_kind == MessageKind::Media && media_id.is_none() {
        return Err(AppError::InvalidInput {
            message: "media_id is required when msg_type is MEDIA".to_owned(),
        });
    }
    if msg_kind != MessageKind::Media && media_id.is_some() {
        return Err(AppError::InvalidInput {
            message: "media_id is only allowed when msg_type is MEDIA".to_owned(),
        });
    }
    Ok((conversation_id, client_msg_id, media_id, msg_kind))
}

fn parse_uuid(raw: &str, field: &str) -> Result<Uuid, AppError> {
    let parsed = Uuid::parse_str(raw).map_err(|_| AppError::InvalidInput {
        message: format!("invalid {field} UUID"),
    })?;
    if parsed.is_nil() {
        return Err(AppError::InvalidInput {
            message: format!("{field} must not be nil"),
        });
    }
    Ok(parsed)
}

fn parse_optional_uuid(raw: &str, field: &str) -> Result<Option<Uuid>, AppError> {
    if raw.is_empty() {
        return Ok(None);
    }
    parse_uuid(raw, field).map(Some)
}

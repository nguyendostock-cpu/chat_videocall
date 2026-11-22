//! Pure Functional Core for conversation RBAC, validation & `SYSTEM_GROUP` event construction.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde_json::json;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_sync_engine::seq_allocator::MessageKind;

use super::types::{MAX_GROUP_TITLE_CHARS, MemberRoleDto};

/// Pure specification of a sequenced `SYSTEM_GROUP` event to persist & emit post-COMMIT.
#[derive(Debug, Clone)]
pub(crate) struct SystemEventSpec<'a> {
    pub(crate) conversation_id: Uuid,
    pub(crate) event_kind: &'a str,
    pub(crate) actor_user_id: Uuid,
    pub(crate) target_user_id: Option<Uuid>,
    pub(crate) new_role: Option<MemberRoleDto>,
    pub(crate) new_title: Option<&'a str>,
    pub(crate) notify_user_ids: Vec<Uuid>,
}

/// Enforces group kick hierarchy: `OWNER` may kick `ADMIN`/`MEMBER`, `ADMIN` may kick `MEMBER`.
pub(crate) fn validate_kick_permission(
    caller_role: MemberRoleDto,
    target_role: MemberRoleDto,
) -> Result<(), AppError> {
    match (caller_role, target_role) {
        (MemberRoleDto::Owner, MemberRoleDto::Admin | MemberRoleDto::Member)
        | (MemberRoleDto::Admin, MemberRoleDto::Member) => Ok(()),
        _ => Err(AppError::Forbidden),
    }
}

/// Validates and trims a group title (`1..=120` chars).
pub(crate) fn validate_group_title(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim().to_owned();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_GROUP_TITLE_CHARS {
        return Err(AppError::InvalidInput {
            message: format!("title must be 1..={MAX_GROUP_TITLE_CHARS} characters"),
        });
    }
    Ok(trimmed)
}

/// Deduplicates non-nil UUIDs while optionally excluding `exclude`.
pub(crate) fn dedup_non_nil_uuids(
    ids: &[Uuid],
    exclude: Option<Uuid>,
) -> Result<Vec<Uuid>, AppError> {
    let mut seen = HashSet::with_capacity(ids.len());
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if id.is_nil() {
            return Err(AppError::InvalidInput {
                message: "user_ids must not contain nil UUID".to_owned(),
            });
        }
        if Some(id) == exclude {
            continue;
        }
        if seen.insert(id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// Builds a sequenced `SYSTEM_GROUP` message + [`proto::ConversationEvent`] whose JSON metadata
/// matches `chat_sync_engine::watermark::parse_system_event` 1:1.
pub(crate) fn build_system_event_parts(
    spec: &SystemEventSpec<'_>,
    timeline_epoch: u32,
    seq_id: u64,
    now: DateTime<Utc>,
) -> (Uuid, String, proto::ConversationEvent, proto::MessageItem) {
    let server_msg_id = Uuid::now_v7();
    let target_str = spec
        .target_user_id
        .map_or_else(String::new, |id| id.to_string());
    let title_str = spec.new_title.unwrap_or_default().to_owned();
    let proto_role = spec
        .new_role
        .map_or(proto::MemberRole::Unspecified, MemberRoleDto::to_proto);

    let metadata_json = json!({
        "event_kind": spec.event_kind,
        "actor_user_id": spec.actor_user_id.to_string(),
        "target_user_id": target_str,
        "new_role": spec.new_role.map(MemberRoleDto::as_db_str),
        "new_title": title_str,
    })
    .to_string();

    let conv_event = proto::ConversationEvent {
        conversation_id: spec.conversation_id.to_string(),
        event_kind: spec.event_kind.to_owned(),
        actor_user_id: spec.actor_user_id.to_string(),
        target_user_id: target_str,
        new_role: proto_role as i32,
        new_title: title_str,
        timeline_epoch,
        seq_id,
    };

    let msg_item = proto::MessageItem {
        server_msg_id: server_msg_id.to_string(),
        client_msg_id: server_msg_id.to_string(),
        conversation_id: spec.conversation_id.to_string(),
        timeline_epoch,
        seq_id,
        sender_id: spec.actor_user_id.to_string(),
        msg_type: MessageKind::SystemGroup.to_proto() as i32,
        body_text: String::new(),
        media: None,
        reply_to_msg_id: String::new(),
        created_at_ms: now.timestamp_millis(),
        edited_at_ms: 0,
        revoked_at_ms: 0,
        e2ee_ciphertext: Vec::new(),
        system_event: Some(conv_event.clone()),
    };

    (server_msg_id, metadata_json, conv_event, msg_item)
}

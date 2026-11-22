//! Read-only in-memory queries (`list_for_user`, `check_send_permission`, `list_member_ids`)
//! for [`super::InMemoryConversationsRepository`].

use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::types::{ConversationSummaryDto, ConversationTypeDto};
use super::in_memory_members::summary_from_conv;
use super::in_memory_repo::InMemoryConversationsInner;

pub(super) fn list_for_user(
    guard: &InMemoryConversationsInner,
    user_id: Uuid,
    cursor: Option<DateTime<Utc>>,
    limit: i64,
) -> (Vec<ConversationSummaryDto>, Option<DateTime<Utc>>) {
    let mut items: Vec<ConversationSummaryDto> = guard
        .conversations
        .values()
        .filter_map(|c| {
            let member = c.members.get(&user_id)?;
            let activity = c.last_message_at.unwrap_or(c.created_at);
            if cursor.is_some_and(|cur| activity >= cur) {
                return None;
            }
            Some(summary_from_conv(c, member.role))
        })
        .collect();

    items.sort_by(|a, b| {
        let a_ts = a.last_message_at.unwrap_or(a.created_at);
        let b_ts = b.last_message_at.unwrap_or(b.created_at);
        b_ts.cmp(&a_ts).then_with(|| b.id.cmp(&a.id))
    });

    let limit_usize = usize::try_from(limit).unwrap_or(50);
    let has_more = items.len() > limit_usize;
    items.truncate(limit_usize);
    let next_cursor = has_more
        .then(|| {
            items
                .last()
                .map(|c| c.last_message_at.unwrap_or(c.created_at))
        })
        .flatten();
    (items, next_cursor)
}

pub(super) fn check_send_permission_local(
    guard: &InMemoryConversationsInner,
    sender_id: Uuid,
    conversation_id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    let conv = guard
        .conversations
        .get(&conversation_id)
        .ok_or(AppError::Forbidden)?;
    if !conv.members.contains_key(&sender_id) {
        return Err(AppError::Forbidden);
    }
    if conv.conv_type != ConversationTypeDto::Direct {
        return Ok(None);
    }
    let peer_id = conv.members.keys().copied().find(|&uid| uid != sender_id);
    if let Some(peer) = peer_id
        && (guard.blocked_pairs.contains(&(sender_id, peer))
            || guard.blocked_pairs.contains(&(peer, sender_id)))
    {
        return Err(AppError::Forbidden);
    }
    Ok(peer_id)
}

pub(super) fn list_member_ids_local(
    guard: &InMemoryConversationsInner,
    caller_id: Uuid,
    conversation_id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    let conv = guard
        .conversations
        .get(&conversation_id)
        .ok_or(AppError::Forbidden)?;
    if !conv.members.contains_key(&caller_id) {
        return Err(AppError::Forbidden);
    }
    let mut ids: Vec<Uuid> = conv.members.keys().copied().collect();
    ids.sort_unstable();
    Ok(ids)
}

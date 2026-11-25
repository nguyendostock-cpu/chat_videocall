//! Read-only in-memory queries (`list_for_user`, `check_send_permission`, `list_member_ids`)
//! for [`super::InMemoryConversationsRepository`].

use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;

use crate::modules::invites::canonical_direct_pair_key;

use super::super::types::{
    ConversationSummaryDto, ConversationTypeDto, CreateConversationOutcome, MemberRoleDto,
};
use super::in_memory_members::summary_from_conv;
use super::in_memory_repo::{InMemoryConversation, InMemoryConversationsInner, InMemoryMember};

pub(super) fn create_direct_local(
    guard: &mut InMemoryConversationsInner,
    creator_id: Uuid,
    peer_id: Uuid,
    now: DateTime<Utc>,
) -> Result<CreateConversationOutcome, AppError> {
    if guard.blocked_pairs.contains(&(creator_id, peer_id))
        || guard.blocked_pairs.contains(&(peer_id, creator_id))
    {
        return Err(AppError::Forbidden);
    }
    if !guard.users.contains_key(&peer_id) {
        return Err(AppError::NotFound);
    }
    let pair_key = canonical_direct_pair_key(creator_id, peer_id);
    if let Some(&existing_id) = guard.direct_by_pair.get(&pair_key)
        && let Some(conv) = guard.conversations.get(&existing_id)
    {
        return Ok(CreateConversationOutcome {
            conversation: summary_from_conv_for_user(
                guard,
                conv,
                creator_id,
                MemberRoleDto::Member,
            ),
            created: false,
            events: Vec::new(),
        });
    }

    let conv_id = Uuid::now_v7();
    let mut members = std::collections::HashMap::new();
    for uid in [creator_id, peer_id] {
        members.insert(
            uid,
            InMemoryMember {
                role: MemberRoleDto::Member,
                joined_at: now,
            },
        );
    }
    let conv = InMemoryConversation {
        id: conv_id,
        conv_type: ConversationTypeDto::Direct,
        title: None,
        avatar_media_id: None,
        head_seq_id: 0,
        timeline_epoch: 1,
        last_message_at: None,
        created_at: now,
        members,
        system_messages: Vec::new(),
    };
    let summary = summary_from_conv_for_user(guard, &conv, creator_id, MemberRoleDto::Member);
    guard.direct_by_pair.insert(pair_key, conv_id);
    guard.conversations.insert(conv_id, conv);
    Ok(CreateConversationOutcome {
        conversation: summary,
        created: true,
        events: Vec::new(),
    })
}

pub(super) fn summary_from_conv_for_user(
    guard: &InMemoryConversationsInner,
    conv: &InMemoryConversation,
    viewer_id: Uuid,
    my_role: MemberRoleDto,
) -> ConversationSummaryDto {
    let mut dto = summary_from_conv(conv, my_role);
    if conv.conv_type == ConversationTypeDto::Direct
        && dto.title.is_none()
        && let Some(peer) = conv
            .members
            .keys()
            .find(|&&uid| uid != viewer_id)
            .and_then(|peer_id| guard.users.get(peer_id))
    {
        let display = peer.display_name.trim();
        let fallback = if display.is_empty() {
            peer.username.trim()
        } else {
            display
        };
        if !fallback.is_empty() {
            dto.title = Some(fallback.to_owned());
        }
        if dto.avatar_media_id.is_none() {
            dto.avatar_media_id = peer.avatar_media_id;
        }
    }
    dto
}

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
            Some(summary_from_conv_for_user(guard, c, user_id, member.role))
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

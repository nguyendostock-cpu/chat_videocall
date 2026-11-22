//! Group mutation & RBAC helpers for [`super::InMemoryConversationsRepository`].

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::domain::{SystemEventSpec, build_system_event_parts, validate_kick_permission};
use super::super::types::{
    ConversationDetailDto, ConversationSummaryDto, ConversationTypeDto, EmittedSystemEvent,
    MAX_GROUP_MEMBERS, MemberItemDto, MemberRoleDto, MutateConversationOutcome,
};
use super::in_memory_repo::{
    InMemoryConversation, InMemoryConversationsInner, InMemoryMember, InMemoryUser,
};

pub(super) fn update_group(
    guard: &mut InMemoryConversationsInner,
    caller_id: Uuid,
    conversation_id: Uuid,
    title: Option<&str>,
    avatar_media_id: Option<Uuid>,
    now: DateTime<Utc>,
) -> Result<MutateConversationOutcome, AppError> {
    let users_snapshot = guard.users.clone();
    let (conv, caller_role) = lock_group_mut(guard, conversation_id, caller_id)?;
    if !matches!(caller_role, MemberRoleDto::Owner | MemberRoleDto::Admin) {
        return Err(AppError::Forbidden);
    }
    if let Some(t) = title {
        conv.title = Some(t.to_owned());
    }
    if let Some(av) = avatar_media_id {
        conv.avatar_media_id = Some(av);
    }
    let ev = append_in_memory_system_event(
        conv,
        SystemEventSpec {
            conversation_id,
            event_kind: "UPDATED",
            actor_user_id: caller_id,
            target_user_id: None,
            new_role: None,
            new_title: title,
            notify_user_ids: Vec::new(),
        },
        now,
    );
    let detail = build_in_memory_detail(conv, &users_snapshot);
    Ok(MutateConversationOutcome {
        detail,
        events: vec![ev],
    })
}

pub(super) fn add_members(
    guard: &mut InMemoryConversationsInner,
    caller_id: Uuid,
    conversation_id: Uuid,
    user_ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<MutateConversationOutcome, AppError> {
    let users_snapshot = guard.users.clone();
    let (conv, caller_role) = lock_group_mut(guard, conversation_id, caller_id)?;
    if !matches!(caller_role, MemberRoleDto::Owner | MemberRoleDto::Admin) {
        return Err(AppError::Forbidden);
    }
    if conv.members.len().saturating_add(user_ids.len()) > MAX_GROUP_MEMBERS {
        return Err(AppError::Conflict {
            message: format!("Group exceeds maximum {MAX_GROUP_MEMBERS} members"),
        });
    }
    let mut events = Vec::new();
    for &uid in user_ids {
        if let Entry::Vacant(slot) = conv.members.entry(uid) {
            slot.insert(InMemoryMember {
                role: MemberRoleDto::Member,
                joined_at: now,
            });
            events.push(append_in_memory_system_event(
                conv,
                SystemEventSpec {
                    conversation_id,
                    event_kind: "MEMBER_ADDED",
                    actor_user_id: caller_id,
                    target_user_id: Some(uid),
                    new_role: Some(MemberRoleDto::Member),
                    new_title: None,
                    notify_user_ids: vec![uid],
                },
                now,
            ));
        }
    }
    let detail = build_in_memory_detail(conv, &users_snapshot);
    Ok(MutateConversationOutcome { detail, events })
}

pub(super) fn update_member_role(
    guard: &mut InMemoryConversationsInner,
    caller_id: Uuid,
    conversation_id: Uuid,
    target_user_id: Uuid,
    new_role: MemberRoleDto,
    now: DateTime<Utc>,
) -> Result<MutateConversationOutcome, AppError> {
    let users_snapshot = guard.users.clone();
    let (conv, caller_role) = lock_group_mut(guard, conversation_id, caller_id)?;
    if caller_role != MemberRoleDto::Owner {
        return Err(AppError::Forbidden);
    }
    if target_user_id == caller_id {
        return Err(AppError::Conflict {
            message: "Owner must transfer ownership before changing own role".to_owned(),
        });
    }
    if !conv.members.contains_key(&target_user_id) {
        return Err(AppError::NotFound);
    }
    if new_role == MemberRoleDto::Owner
        && let Some(prev_owner) = conv.members.get_mut(&caller_id)
    {
        prev_owner.role = MemberRoleDto::Admin;
    }
    if let Some(target) = conv.members.get_mut(&target_user_id) {
        target.role = new_role;
    }
    let ev = append_in_memory_system_event(
        conv,
        SystemEventSpec {
            conversation_id,
            event_kind: "ROLE_CHANGED",
            actor_user_id: caller_id,
            target_user_id: Some(target_user_id),
            new_role: Some(new_role),
            new_title: None,
            notify_user_ids: vec![target_user_id],
        },
        now,
    );
    let detail = build_in_memory_detail(conv, &users_snapshot);
    Ok(MutateConversationOutcome {
        detail,
        events: vec![ev],
    })
}

pub(super) fn remove_member(
    guard: &mut InMemoryConversationsInner,
    caller_id: Uuid,
    conversation_id: Uuid,
    target_user_id: Uuid,
    successor_user_id: Option<Uuid>,
    now: DateTime<Utc>,
) -> Result<Vec<EmittedSystemEvent>, AppError> {
    let (conv, caller_role) = lock_group_mut(guard, conversation_id, caller_id)?;
    let mut events = Vec::new();

    if caller_id == target_user_id {
        if caller_role == MemberRoleDto::Owner && conv.members.len() > 1 {
            let ev = promote_in_memory_successor(
                conv,
                conversation_id,
                caller_id,
                successor_user_id,
                now,
            )?;
            events.push(ev);
        }
    } else {
        let target_role = conv
            .members
            .get(&target_user_id)
            .map(|m| m.role)
            .ok_or(AppError::NotFound)?;
        validate_kick_permission(caller_role, target_role)?;
    }

    conv.members.remove(&target_user_id);
    events.push(append_in_memory_system_event(
        conv,
        SystemEventSpec {
            conversation_id,
            event_kind: "MEMBER_REMOVED",
            actor_user_id: caller_id,
            target_user_id: Some(target_user_id),
            new_role: None,
            new_title: None,
            notify_user_ids: vec![target_user_id],
        },
        now,
    ));
    Ok(events)
}

fn lock_group_mut(
    guard: &mut InMemoryConversationsInner,
    conversation_id: Uuid,
    caller_id: Uuid,
) -> Result<(&mut InMemoryConversation, MemberRoleDto), AppError> {
    let conv = guard
        .conversations
        .get_mut(&conversation_id)
        .ok_or(AppError::Forbidden)?;
    if conv.conv_type != ConversationTypeDto::Group {
        return Err(AppError::Forbidden);
    }
    let caller_role = conv
        .members
        .get(&caller_id)
        .map(|m| m.role)
        .ok_or(AppError::Forbidden)?;
    Ok((conv, caller_role))
}

fn promote_in_memory_successor(
    conv: &mut InMemoryConversation,
    conversation_id: Uuid,
    caller_id: Uuid,
    successor_user_id: Option<Uuid>,
    now: DateTime<Utc>,
) -> Result<EmittedSystemEvent, AppError> {
    let succ_id = successor_user_id.ok_or_else(|| AppError::Conflict {
        message: "OWNER must specify successor_user_id before leaving a non-empty group".to_owned(),
    })?;
    if succ_id == caller_id {
        return Err(AppError::InvalidInput {
            message: "successor_user_id must be another member".to_owned(),
        });
    }
    let Some(succ_member) = conv.members.get_mut(&succ_id) else {
        return Err(AppError::InvalidInput {
            message: "successor_user_id is not a member of this group".to_owned(),
        });
    };
    succ_member.role = MemberRoleDto::Owner;
    Ok(append_in_memory_system_event(
        conv,
        SystemEventSpec {
            conversation_id,
            event_kind: "ROLE_CHANGED",
            actor_user_id: caller_id,
            target_user_id: Some(succ_id),
            new_role: Some(MemberRoleDto::Owner),
            new_title: None,
            notify_user_ids: vec![succ_id],
        },
        now,
    ))
}

pub(super) fn build_in_memory_detail(
    conv: &InMemoryConversation,
    users: &HashMap<Uuid, InMemoryUser>,
) -> ConversationDetailDto {
    let mut members: Vec<MemberItemDto> = conv
        .members
        .iter()
        .map(|(uid, m)| {
            let (username, display_name, avatar_media_id) = users.get(uid).map_or_else(
                || (uid.to_string(), "User".to_owned(), None),
                |u| {
                    (
                        u.username.clone(),
                        u.display_name.clone(),
                        u.avatar_media_id,
                    )
                },
            );
            MemberItemDto {
                user_id: *uid,
                username,
                display_name,
                avatar_media_id,
                role: m.role,
                joined_at: m.joined_at,
            }
        })
        .collect();
    members.sort_by(|a, b| {
        a.joined_at
            .cmp(&b.joined_at)
            .then_with(|| a.user_id.cmp(&b.user_id))
    });

    ConversationDetailDto {
        id: conv.id,
        conv_type: conv.conv_type,
        title: conv.title.clone(),
        avatar_media_id: conv.avatar_media_id,
        head_seq_id: conv.head_seq_id,
        timeline_epoch: conv.timeline_epoch,
        last_message_at: conv.last_message_at,
        created_at: conv.created_at,
        members,
    }
}

pub(super) fn append_in_memory_system_event(
    conv: &mut InMemoryConversation,
    spec: SystemEventSpec<'_>,
    now: DateTime<Utc>,
) -> EmittedSystemEvent {
    conv.head_seq_id = conv.head_seq_id.saturating_add(1);
    conv.last_message_at = Some(now);
    let epoch_u32 = u32::try_from(conv.timeline_epoch).unwrap_or(1);
    let seq_u64 = u64::try_from(conv.head_seq_id).unwrap_or(1);
    let (_msg_id, _meta, event, message) = build_system_event_parts(&spec, epoch_u32, seq_u64, now);
    conv.system_messages.push(message.clone());
    EmittedSystemEvent {
        event,
        message,
        notify_user_ids: spec.notify_user_ids,
    }
}

pub(super) fn summary_from_conv(
    conv: &InMemoryConversation,
    my_role: MemberRoleDto,
) -> ConversationSummaryDto {
    ConversationSummaryDto {
        id: conv.id,
        conv_type: conv.conv_type,
        title: conv.title.clone(),
        avatar_media_id: conv.avatar_media_id,
        my_role,
        head_seq_id: conv.head_seq_id,
        timeline_epoch: conv.timeline_epoch,
        last_message_at: conv.last_message_at,
        created_at: conv.created_at,
    }
}

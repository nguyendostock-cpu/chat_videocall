//! In-memory test repository for conversations (`WP-06`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

use crate::modules::blocks::UserBlockChecker;
use crate::modules::invites::canonical_direct_pair_key;

use super::super::domain::SystemEventSpec;
use super::super::types::{
    ConversationDetailDto, ConversationSummaryDto, ConversationTypeDto, CreateConversationOutcome,
    EmittedSystemEvent, MemberRoleDto, MutateConversationOutcome,
};
use super::ConversationsRepository;
use super::in_memory_members::{
    self, append_in_memory_system_event, build_in_memory_detail, summary_from_conv,
};
use super::in_memory_queries;

#[derive(Debug, Clone)]
pub(super) struct InMemoryUser {
    pub(super) username: String,
    pub(super) display_name: String,
    pub(super) avatar_media_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub(super) struct InMemoryMember {
    pub(super) role: MemberRoleDto,
    pub(super) joined_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub(super) struct InMemoryConversation {
    pub(super) id: Uuid,
    pub(super) conv_type: ConversationTypeDto,
    pub(super) title: Option<String>,
    pub(super) avatar_media_id: Option<Uuid>,
    pub(super) head_seq_id: i64,
    pub(super) timeline_epoch: i32,
    pub(super) last_message_at: Option<DateTime<Utc>>,
    pub(super) created_at: DateTime<Utc>,
    pub(super) members: HashMap<Uuid, InMemoryMember>,
    pub(super) system_messages: Vec<proto::MessageItem>,
}

#[derive(Debug, Default)]
pub(super) struct InMemoryConversationsInner {
    pub(super) users: HashMap<Uuid, InMemoryUser>,
    pub(super) conversations: HashMap<Uuid, InMemoryConversation>,
    pub(super) direct_by_pair: HashMap<String, Uuid>,
    pub(super) blocked_pairs: HashSet<(Uuid, Uuid)>,
}

/// Deterministic in-memory implementation of [`ConversationsRepository`] for unit tests.
#[derive(Debug)]
pub struct InMemoryConversationsRepository {
    inner: Mutex<InMemoryConversationsInner>,
    external_block_checker: Option<Arc<dyn UserBlockChecker>>,
}

impl Default for InMemoryConversationsRepository {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryConversationsRepository {
    /// Creates an empty in-memory conversations repository.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(InMemoryConversationsInner::default()),
            external_block_checker: None,
        }
    }

    /// Creates an in-memory conversations repository wired to a shared [`UserBlockChecker`].
    #[must_use]
    pub fn with_block_checker(block_checker: Arc<dyn UserBlockChecker>) -> Self {
        Self {
            inner: Mutex::new(InMemoryConversationsInner::default()),
            external_block_checker: Some(block_checker),
        }
    }

    /// Registers a test user in memory.
    pub async fn register_user(&self, id: Uuid, username: &str, display_name: &str) {
        let mut guard = self.inner.lock().await;
        guard.users.insert(
            id,
            InMemoryUser {
                username: username.to_owned(),
                display_name: display_name.to_owned(),
                avatar_media_id: None,
            },
        );
    }

    /// Adds a directional block `(blocker_id -> target_user_id)` for tests without an external checker.
    pub async fn add_block(&self, blocker_id: Uuid, target_user_id: Uuid) {
        let mut guard = self.inner.lock().await;
        guard.blocked_pairs.insert((blocker_id, target_user_id));
    }

    /// Returns recorded `SYSTEM_GROUP` messages for `conversation_id`.
    pub async fn system_messages(&self, conversation_id: Uuid) -> Vec<proto::MessageItem> {
        let guard = self.inner.lock().await;
        guard
            .conversations
            .get(&conversation_id)
            .map(|c| c.system_messages.clone())
            .unwrap_or_default()
    }
}

#[async_trait]
impl ConversationsRepository for InMemoryConversationsRepository {
    async fn list_for_user(
        &self,
        user_id: Uuid,
        cursor: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<(Vec<ConversationSummaryDto>, Option<DateTime<Utc>>), AppError> {
        let guard = self.inner.lock().await;
        Ok(in_memory_queries::list_for_user(
            &guard, user_id, cursor, limit,
        ))
    }

    async fn create_direct(
        &self,
        creator_id: Uuid,
        peer_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError> {
        if let Some(ref checker) = self.external_block_checker {
            checker
                .ensure_not_blocked_either_way(creator_id, peer_id)
                .await?;
        }
        let mut guard = self.inner.lock().await;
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
                conversation: summary_from_conv(conv, MemberRoleDto::Member),
                created: false,
                events: Vec::new(),
            });
        }

        let conv_id = Uuid::now_v7();
        let mut members = HashMap::new();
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
        let summary = summary_from_conv(&conv, MemberRoleDto::Member);
        guard.direct_by_pair.insert(pair_key, conv_id);
        guard.conversations.insert(conv_id, conv);
        Ok(CreateConversationOutcome {
            conversation: summary,
            created: true,
            events: Vec::new(),
        })
    }

    async fn create_group(
        &self,
        creator_id: Uuid,
        title: &str,
        other_member_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError> {
        let mut guard = self.inner.lock().await;
        let conv_id = Uuid::now_v7();
        let mut members = HashMap::new();
        members.insert(
            creator_id,
            InMemoryMember {
                role: MemberRoleDto::Owner,
                joined_at: now,
            },
        );
        for &uid in other_member_ids {
            members.entry(uid).or_insert(InMemoryMember {
                role: MemberRoleDto::Member,
                joined_at: now,
            });
        }
        let mut conv = InMemoryConversation {
            id: conv_id,
            conv_type: ConversationTypeDto::Group,
            title: Some(title.to_owned()),
            avatar_media_id: None,
            head_seq_id: 0,
            timeline_epoch: 1,
            last_message_at: None,
            created_at: now,
            members,
            system_messages: Vec::new(),
        };
        let mut notify_users = Vec::with_capacity(other_member_ids.len().saturating_add(1));
        notify_users.push(creator_id);
        notify_users.extend_from_slice(other_member_ids);
        let ev = append_in_memory_system_event(
            &mut conv,
            SystemEventSpec {
                conversation_id: conv_id,
                event_kind: "CREATED",
                actor_user_id: creator_id,
                target_user_id: None,
                new_role: Some(MemberRoleDto::Owner),
                new_title: Some(title),
                notify_user_ids: notify_users,
            },
            now,
        );
        let summary = summary_from_conv(&conv, MemberRoleDto::Owner);
        guard.conversations.insert(conv_id, conv);
        Ok(CreateConversationOutcome {
            conversation: summary,
            created: true,
            events: vec![ev],
        })
    }

    async fn get_detail(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<ConversationDetailDto, AppError> {
        let guard = self.inner.lock().await;
        let conv = guard
            .conversations
            .get(&conversation_id)
            .ok_or(AppError::Forbidden)?;
        if !conv.members.contains_key(&caller_id) {
            return Err(AppError::Forbidden);
        }
        Ok(build_in_memory_detail(conv, &guard.users))
    }

    async fn fetch_detail_unscoped(
        &self,
        conversation_id: Uuid,
    ) -> Result<Option<ConversationDetailDto>, AppError> {
        let guard = self.inner.lock().await;
        Ok(guard
            .conversations
            .get(&conversation_id)
            .map(|conv| build_in_memory_detail(conv, &guard.users)))
    }

    async fn check_send_permission(
        &self,
        sender_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<(), AppError> {
        let direct_peer = {
            let guard = self.inner.lock().await;
            in_memory_queries::check_send_permission_local(&guard, sender_id, conversation_id)?
        };
        if let Some(peer_id) = direct_peer
            && let Some(ref checker) = self.external_block_checker
        {
            checker
                .ensure_not_blocked_either_way(sender_id, peer_id)
                .await?;
        }
        Ok(())
    }

    async fn list_member_ids(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<Vec<Uuid>, AppError> {
        let guard = self.inner.lock().await;
        in_memory_queries::list_member_ids_local(&guard, caller_id, conversation_id)
    }

    async fn update_group(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        title: Option<&str>,
        avatar_media_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        let mut guard = self.inner.lock().await;
        in_memory_members::update_group(
            &mut guard,
            caller_id,
            conversation_id,
            title,
            avatar_media_id,
            now,
        )
    }

    async fn add_members(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        user_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        let mut guard = self.inner.lock().await;
        in_memory_members::add_members(&mut guard, caller_id, conversation_id, user_ids, now)
    }

    async fn update_member_role(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        new_role: MemberRoleDto,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        let mut guard = self.inner.lock().await;
        in_memory_members::update_member_role(
            &mut guard,
            caller_id,
            conversation_id,
            target_user_id,
            new_role,
            now,
        )
    }

    async fn remove_member(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        successor_user_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<Vec<EmittedSystemEvent>, AppError> {
        let mut guard = self.inner.lock().await;
        in_memory_members::remove_member(
            &mut guard,
            caller_id,
            conversation_id,
            target_user_id,
            successor_user_id,
            now,
        )
    }
}

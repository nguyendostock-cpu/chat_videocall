//! Persistence boundary, `PostgreSQL` adapter and in-memory test repository for conversations (`WP-06`).

mod conv_repo;
mod in_memory_members;
mod in_memory_queries;
mod in_memory_repo;
mod member_repo;
mod send_access_repo;
mod system_event_repo;

use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::error::AppError;

use super::types::{
    ConversationDetailDto, ConversationSummaryDto, CreateConversationOutcome, EmittedSystemEvent,
    MemberRoleDto, MutateConversationOutcome,
};

pub use in_memory_repo::InMemoryConversationsRepository;

/// Persistence boundary for `/api/v1/conversations*`.
#[async_trait]
pub trait ConversationsRepository: Send + Sync + fmt::Debug {
    /// Lists conversations where `user_id` is a member, ordered by activity DESC.
    async fn list_for_user(
        &self,
        user_id: Uuid,
        cursor: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<(Vec<ConversationSummaryDto>, Option<DateTime<Utc>>), AppError>;

    /// Creates or reuses a 1-1 `DIRECT` conversation after enforcing bidirectional `user_blocks`.
    async fn create_direct(
        &self,
        creator_id: Uuid,
        peer_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError>;

    /// Creates a `GROUP` conversation (`creator_id` = `OWNER`), allocating a `CREATED` system event.
    async fn create_group(
        &self,
        creator_id: Uuid,
        title: &str,
        other_member_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError>;

    /// Fetches conversation details + member list only if `caller_id` is a member (else `403`).
    async fn get_detail(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<ConversationDetailDto, AppError>;

    /// Fetches conversation details + member list without per-caller filtering so
    /// [`chat_sync_engine::coalescer::SingleflightCoalescer`] can coalesce concurrent readers
    /// (`500 -> 1` DB query) while callers enforce membership in memory (anti-IDOR).
    async fn fetch_detail_unscoped(
        &self,
        conversation_id: Uuid,
    ) -> Result<Option<ConversationDetailDto>, AppError>;

    /// Verifies `sender_id` is a member of `conversation_id` and (for `DIRECT` rooms) not
    /// blocked in either direction in a single lock-free roundtrip (else `403`).
    async fn check_send_permission(
        &self,
        sender_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<(), AppError>;

    /// Lists conversation member IDs in ascending order only if `caller_id` is a member
    /// (else `403`).
    async fn list_member_ids(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<Vec<Uuid>, AppError>;

    /// Updates group `title` / `avatar_media_id` (`OWNER`/`ADMIN` only) and emits `UPDATED` event.
    async fn update_group(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        title: Option<&str>,
        avatar_media_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError>;

    /// Adds members to a group (`OWNER`/`ADMIN` only) and emits `MEMBER_ADDED` events.
    async fn add_members(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        user_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError>;

    /// Updates a member's role (`OWNER` only). Promoting a target to `OWNER` atomically demotes
    /// the previous `OWNER` to `ADMIN`.
    async fn update_member_role(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        new_role: MemberRoleDto,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError>;

    /// Removes a member or processes self-leave (`OWNER` leaving while other members remain
    /// requires `successor_user_id`, else `409 CONFLICT`).
    async fn remove_member(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        successor_user_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<Vec<EmittedSystemEvent>, AppError>;
}

/// `PostgreSQL` 18 implementation of [`ConversationsRepository`].
#[derive(Debug, Clone)]
pub struct PgConversationsRepository {
    pool: PgPool,
    read_pool: Option<PgPool>,
}

impl PgConversationsRepository {
    /// Creates a new `PostgreSQL` conversations repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self {
            pool,
            read_pool: None,
        }
    }

    /// Attaches an optional read-replica pool used for coalesced read-only queries (`US-044`).
    #[must_use]
    pub fn with_read_pool(mut self, read_pool: Option<PgPool>) -> Self {
        self.read_pool = read_pool;
        self
    }

    fn effective_read_pool(&self) -> &PgPool {
        self.read_pool.as_ref().unwrap_or(&self.pool)
    }
}

#[async_trait]
impl ConversationsRepository for PgConversationsRepository {
    async fn list_for_user(
        &self,
        user_id: Uuid,
        cursor: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<(Vec<ConversationSummaryDto>, Option<DateTime<Utc>>), AppError> {
        conv_repo::list_for_user(&self.pool, user_id, cursor, limit).await
    }

    async fn create_direct(
        &self,
        creator_id: Uuid,
        peer_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError> {
        conv_repo::create_direct(&self.pool, creator_id, peer_id, now).await
    }

    async fn create_group(
        &self,
        creator_id: Uuid,
        title: &str,
        other_member_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<CreateConversationOutcome, AppError> {
        conv_repo::create_group(&self.pool, creator_id, title, other_member_ids, now).await
    }

    async fn get_detail(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<ConversationDetailDto, AppError> {
        conv_repo::get_detail(self.effective_read_pool(), caller_id, conversation_id).await
    }

    async fn fetch_detail_unscoped(
        &self,
        conversation_id: Uuid,
    ) -> Result<Option<ConversationDetailDto>, AppError> {
        conv_repo::fetch_detail_unscoped(self.effective_read_pool(), conversation_id).await
    }

    async fn check_send_permission(
        &self,
        sender_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<(), AppError> {
        send_access_repo::check_send_permission(&self.pool, sender_id, conversation_id).await
    }

    async fn list_member_ids(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<Vec<Uuid>, AppError> {
        send_access_repo::list_member_ids(&self.pool, caller_id, conversation_id).await
    }

    async fn update_group(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        title: Option<&str>,
        avatar_media_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        conv_repo::update_group(
            &self.pool,
            caller_id,
            conversation_id,
            title,
            avatar_media_id,
            now,
        )
        .await
    }

    async fn add_members(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        user_ids: &[Uuid],
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        member_repo::add_members(&self.pool, caller_id, conversation_id, user_ids, now).await
    }

    async fn update_member_role(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        new_role: MemberRoleDto,
        now: DateTime<Utc>,
    ) -> Result<MutateConversationOutcome, AppError> {
        member_repo::update_member_role(
            &self.pool,
            caller_id,
            conversation_id,
            target_user_id,
            new_role,
            now,
        )
        .await
    }

    async fn remove_member(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
        target_user_id: Uuid,
        successor_user_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<Vec<EmittedSystemEvent>, AppError> {
        member_repo::remove_member(
            &self.pool,
            caller_id,
            conversation_id,
            target_user_id,
            successor_user_id,
            now,
        )
        .await
    }
}

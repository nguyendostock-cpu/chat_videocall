//! Hexagonal port traits and production adapters (`PostgreSQL` runtime queries, `WsHub`,
//! `PushDispatcher`, `SeqAllocator`, `RateLimitState`) for 1-1 call signaling (`WP-15`).

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use governor::clock::Clock as GovernorClock;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_sync_engine::map_sqlx_error;
use chat_sync_engine::seq_allocator::{SeqAllocator, SeqStore};

use crate::middleware::{RateLimitBucket, RateLimitState};
use crate::modules::blocks::{UserBlockChecker, assert_direct_message_allowed};
use crate::modules::conversations::{ConversationTypeDto, ConversationsRepository};
use crate::push::{
    CallCancelPushRequest, IncomingCallPushRequest, PushDispatchReport, PushDispatcher,
};
use crate::ws::{FramePriority, WsHub};

use super::types::{CallEventRecord, DirectRoomInfo, RecordedCallEvent};

/// SQL: Fetch conversation type for 1-1 `DIRECT` call authorization.
pub const SQL_GET_DIRECT_CONVERSATION_TYPE: &str = "\
SELECT conv_type \
FROM conversations \
WHERE id = $1";

/// SQL: Fetch all members and display names for a `DIRECT` conversation.
pub const SQL_LIST_DIRECT_MEMBERS: &str = "\
SELECT m.user_id, u.display_name \
FROM conversation_members m \
INNER JOIN users u ON u.id = m.user_id \
WHERE m.conversation_id = $1 AND u.status <> 'DELETED'";

/// SQL: Bidirectional `user_blocks` check (`US-006` AC#1).
pub const SQL_IS_BLOCKED_EITHER_WAY: &str = "\
SELECT 1 \
FROM user_blocks \
WHERE (blocker_id = $1 AND blocked_id = $2) \
   OR (blocker_id = $2 AND blocked_id = $1) \
LIMIT 1";

/// Verifies `DIRECT` conversation membership and bidirectional `user_blocks` before a call starts.
#[async_trait]
pub trait DirectRoomChecker: Send + Sync + fmt::Debug {
    /// Ensures `conversation_id` is `DIRECT`, `caller_id` is a member, and no 2-way block exists.
    async fn verify_direct_call_allowed(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<DirectRoomInfo, AppError>;
}

/// Rate-limit port enforcing `CallInitiateUser <= 5/min/user` (`US-017`).
pub trait CallRateLimiter: Send + Sync + fmt::Debug {
    /// Consumes one token from the per-user call initiation GCRA bucket.
    fn check_call_initiate(&self, user_id: Uuid) -> Result<(), AppError>;
}

/// Binary WebSocket delivery port for real-time signaling frames (`FramePriority::Control`).
pub trait WsDeliverer: Send + Sync + fmt::Debug {
    /// Delivers `payload` to all active WS sessions belonging to `user_id`.
    fn send_to_user(
        &self,
        user_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize;

    /// Delivers `payload` to all active WS sessions matching `(user_id, device_id)`.
    fn send_to_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize;

    /// Delivers `payload` to sibling devices of `user_id` (excluding `exclude_device_id` where supported).
    fn send_to_user_excluding_device(
        &self,
        user_id: Uuid,
        exclude_device_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize;
}

/// Asynchronous Zero-PII push notification port (`PushKit` / `FCM`).
#[async_trait]
pub trait PushPort: Send + Sync + fmt::Debug {
    /// Sends incoming call push alerts to offline/background callee devices.
    async fn send_incoming_call(&self, req: IncomingCallPushRequest) -> PushDispatchReport;

    /// Sends call cancel / answered-elsewhere push alerts to stop background ringing.
    async fn send_call_cancel(&self, req: CallCancelPushRequest) -> PushDispatchReport;
}

/// Persistence port recording terminal `MESSAGE_TYPE_CALL_EVENT` items with monotonic `seq_id`.
#[async_trait]
pub trait CallEventRecorder: Send + Sync + fmt::Debug {
    /// Persists one `MESSAGE_TYPE_CALL_EVENT` into conversation history and returns its `seq_id`.
    async fn record_call_event(
        &self,
        event: &CallEventRecord,
    ) -> Result<RecordedCallEvent, AppError>;
}

impl<C> CallRateLimiter for RateLimitState<C>
where
    C: GovernorClock + Clone + Send + Sync,
{
    fn check_call_initiate(&self, user_id: Uuid) -> Result<(), AppError> {
        self.check_user(RateLimitBucket::CallInitiateUser, user_id)
    }
}

/// Production [`WsDeliverer`] backed by [`WsHub`].
#[derive(Debug, Clone)]
pub struct WsHubDeliverer {
    hub: Arc<WsHub>,
}

impl WsHubDeliverer {
    /// Wraps a gateway [`WsHub`].
    #[must_use]
    pub fn new(hub: Arc<WsHub>) -> Self {
        Self { hub }
    }
}

impl WsDeliverer for WsHubDeliverer {
    fn send_to_user(
        &self,
        user_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        self.hub.send_to_user(user_id, payload, priority)
    }

    fn send_to_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        self.hub
            .send_to_device(user_id, device_id, payload, priority)
    }

    fn send_to_user_excluding_device(
        &self,
        user_id: Uuid,
        _exclude_device_id: Uuid,
        payload: &proto::WirePayload,
        priority: FramePriority,
    ) -> usize {
        // `CallAnsweredElsewhere` embeds `winning_device_id`, allowing the winning device to ignore it.
        self.hub.send_to_user(user_id, payload, priority)
    }
}

#[async_trait]
impl PushPort for PushDispatcher {
    async fn send_incoming_call(&self, req: IncomingCallPushRequest) -> PushDispatchReport {
        self.dispatch_incoming_call(&req).await
    }

    async fn send_call_cancel(&self, req: CallCancelPushRequest) -> PushDispatchReport {
        self.dispatch_call_cancel(&req).await
    }
}

/// Production [`CallEventRecorder`] delegating to `chat-sync-engine` [`SeqAllocator`].
#[derive(Debug)]
pub struct SyncEngineCallEventRecorder<S: SeqStore> {
    seq_allocator: Arc<SeqAllocator<S>>,
}

impl<S: SeqStore> SyncEngineCallEventRecorder<S> {
    /// Wraps a [`SeqAllocator`] for gap-free `MESSAGE_TYPE_CALL_EVENT` persistence.
    #[must_use]
    pub fn new(seq_allocator: Arc<SeqAllocator<S>>) -> Self {
        Self { seq_allocator }
    }
}

#[async_trait]
impl<S: SeqStore + 'static> CallEventRecorder for SyncEngineCallEventRecorder<S> {
    async fn record_call_event(
        &self,
        event: &CallEventRecord,
    ) -> Result<RecordedCallEvent, AppError> {
        let input = event.to_allocate_message_input();
        let allocated = self.seq_allocator.allocate_message(&input).await?;
        Ok(RecordedCallEvent {
            conversation_id: allocated.conversation_id,
            server_msg_id: allocated.server_msg_id,
            client_msg_id: allocated.client_msg_id,
            timeline_epoch: allocated.timeline_epoch,
            seq_id: allocated.seq_id,
            created_at_ms: allocated.created_at.timestamp_millis(),
        })
    }
}

/// VSA-facade adapter implementing [`DirectRoomChecker`] over existing gateway repositories.
#[derive(Debug, Clone)]
pub struct FacadeDirectRoomChecker {
    conversations: Arc<dyn ConversationsRepository>,
    block_checker: Arc<dyn UserBlockChecker>,
}

impl FacadeDirectRoomChecker {
    /// Wraps [`ConversationsRepository`] and [`UserBlockChecker`] for clean Wave 3 wiring.
    #[must_use]
    pub fn new(
        conversations: Arc<dyn ConversationsRepository>,
        block_checker: Arc<dyn UserBlockChecker>,
    ) -> Self {
        Self {
            conversations,
            block_checker,
        }
    }
}

#[async_trait]
impl DirectRoomChecker for FacadeDirectRoomChecker {
    async fn verify_direct_call_allowed(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<DirectRoomInfo, AppError> {
        let detail = self
            .conversations
            .get_detail(caller_id, conversation_id)
            .await?;
        if detail.conv_type != ConversationTypeDto::Direct {
            return Err(AppError::InvalidInput {
                message: "1-1 P2P calls are only supported in DIRECT conversations".to_owned(),
            });
        }
        let caller_display_name = detail
            .members
            .iter()
            .find(|m| m.user_id == caller_id)
            .map(|m| m.display_name.clone())
            .ok_or(AppError::Forbidden)?;
        let peer_user_id = detail
            .members
            .iter()
            .find(|m| m.user_id != caller_id)
            .map(|m| m.user_id)
            .ok_or(AppError::NotFound)?;

        assert_direct_message_allowed(self.block_checker.as_ref(), caller_id, peer_user_id).await?;
        Ok(DirectRoomInfo {
            conversation_id,
            peer_user_id,
            caller_display_name,
        })
    }
}

#[derive(FromRow)]
struct DirectMemberRow {
    user_id: Uuid,
    display_name: String,
}

/// Direct `PostgreSQL` runtime adapter implementing [`DirectRoomChecker`] (`sqlx::query_as`).
#[derive(Debug, Clone)]
pub struct PgDirectRoomChecker {
    pool: PgPool,
}

impl PgDirectRoomChecker {
    /// Creates a `PostgreSQL`-backed [`DirectRoomChecker`].
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl DirectRoomChecker for PgDirectRoomChecker {
    async fn verify_direct_call_allowed(
        &self,
        caller_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<DirectRoomInfo, AppError> {
        let conv_type_row: Option<(String,)> = sqlx::query_as(SQL_GET_DIRECT_CONVERSATION_TYPE)
            .bind(conversation_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        let Some((conv_type,)) = conv_type_row else {
            return Err(AppError::Forbidden);
        };
        if conv_type != "DIRECT" {
            return Err(AppError::InvalidInput {
                message: "1-1 P2P calls are only supported in DIRECT conversations".to_owned(),
            });
        }

        let members: Vec<DirectMemberRow> = sqlx::query_as(SQL_LIST_DIRECT_MEMBERS)
            .bind(conversation_id)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        let caller_display_name = members
            .iter()
            .find(|m| m.user_id == caller_id)
            .map(|m| m.display_name.clone())
            .ok_or(AppError::Forbidden)?;
        let peer_user_id = members
            .iter()
            .find(|m| m.user_id != caller_id)
            .map(|m| m.user_id)
            .ok_or(AppError::NotFound)?;

        let blocked: Option<(i32,)> = sqlx::query_as(SQL_IS_BLOCKED_EITHER_WAY)
            .bind(caller_id)
            .bind(peer_user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        if blocked.is_some() {
            return Err(AppError::Forbidden);
        }

        Ok(DirectRoomInfo {
            conversation_id,
            peer_user_id,
            caller_display_name,
        })
    }
}

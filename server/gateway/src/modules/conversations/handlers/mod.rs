//! Shared state, system event fanout and router wiring for `/api/v1/conversations*` (`WP-06`).

mod crud_handlers;
mod member_handlers;

use std::sync::Arc;

use axum::Router;
use axum::extract::FromRef;
use axum::routing::{get, patch, post};
use sqlx::PgPool;
use tracing::warn;
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker};

use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;

use super::repo::{ConversationsRepository, PgConversationsRepository};
use super::types::EmittedSystemEvent;

pub use crud_handlers::{
    create_conversation, get_conversation, list_conversations, update_conversation,
};
pub use member_handlers::{add_members, remove_member, update_member_role};

/// Shared state for `/api/v1/conversations*` routes ready for `WP-09` wiring.
#[derive(Debug, Clone)]
pub struct ConversationsState {
    pub repo: Arc<dyn ConversationsRepository>,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub clock: Arc<dyn Clock>,
}

impl ConversationsState {
    /// Creates production [`ConversationsState`] backed by `PostgreSQL`.
    #[must_use]
    pub fn from_pg(
        pool: PgPool,
        rate_limiter: Arc<RateLimitState>,
        broker: Arc<dyn MessageBroker>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repo: Arc::new(PgConversationsRepository::new(pool)),
            rate_limiter,
            broker,
            clock,
        }
    }
}

/// Mounts `/api/v1/conversations*` CRUD & RBAC member routes.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    ConversationsState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new()
        .route(
            "/api/v1/conversations",
            get(list_conversations).post(create_conversation),
        )
        .route(
            "/api/v1/conversations/{conversation_id}",
            get(get_conversation).patch(update_conversation),
        )
        .route(
            "/api/v1/conversations/{conversation_id}/members",
            post(add_members),
        )
        .route(
            "/api/v1/conversations/{conversation_id}/members/{user_id}",
            patch(update_member_role).delete(remove_member),
        )
}

pub(super) async fn publish_system_events(
    broker: &dyn MessageBroker,
    conversation_id: Uuid,
    events: &[EmittedSystemEvent],
) {
    for emitted in events {
        publish_one_system_event(broker, conversation_id, emitted).await;
    }
}

async fn publish_one_system_event(
    broker: &dyn MessageBroker,
    conversation_id: Uuid,
    emitted: &EmittedSystemEvent,
) {
    publish_or_warn(
        broker,
        conversation_id,
        BrokerTopic::Conversation(conversation_id),
        BrokerEvent::ConversationUpdated(emitted.event.clone()),
        "failed to publish ConversationUpdated event",
    )
    .await;
    publish_or_warn(
        broker,
        conversation_id,
        BrokerTopic::Conversation(conversation_id),
        BrokerEvent::MessageDelivered(Box::new(emitted.message.clone())),
        "failed to publish SYSTEM_GROUP MessageDelivered event",
    )
    .await;
    for &uid in &emitted.notify_user_ids {
        publish_or_warn(
            broker,
            conversation_id,
            BrokerTopic::User(uid),
            BrokerEvent::ConversationUpdated(emitted.event.clone()),
            "failed to publish user-scoped ConversationUpdated event",
        )
        .await;
    }
}

async fn publish_or_warn(
    broker: &dyn MessageBroker,
    conversation_id: Uuid,
    topic: BrokerTopic,
    event: BrokerEvent,
    err_msg: &'static str,
) {
    if let Err(err) = broker.publish(topic, event).await {
        warn!(
            service = "gateway",
            conversation_id = %conversation_id,
            error_code = err.error_code().as_str(),
            "{err_msg}"
        );
    }
}

//! `PostgreSQL` and in-memory metadata repository for `GET /api/v1/calls/active` (`HRK-W5-03`).
//!
//! Uses `SQLX_OFFLINE`-safe `sqlx::query_as` with a single `ANY($2)` batch query for SFU rooms
//! and zero queries when RAM yields no candidates.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::map_sqlx_error;

use super::types::ActiveSfuConversationMeta;

/// SQL: Single batch verification of `conversation_members`, clean title, and `SFrame` requirement.
pub const SQL_BATCH_VERIFY_ACTIVE_SFU_ROOMS: &str = "\
SELECT cm.conversation_id, \
       COALESCE(NULLIF(BTRIM(c.title), ''), 'Group Call'), \
       COALESCE(e.e2ee_enabled, FALSE) OR COALESCE(e.sframe_enabled, FALSE) \
FROM conversation_members cm \
INNER JOIN conversations c ON c.id = cm.conversation_id \
LEFT JOIN conversation_e2ee_state e ON e.conversation_id = cm.conversation_id \
WHERE cm.user_id = $1 AND cm.conversation_id = ANY($2)";

/// SQL: Fetch clean display name for the remote participant of an active 1-1 P2P call.
pub const SQL_GET_CALL_PEER_DISPLAY_NAME: &str = "\
SELECT COALESCE(NULLIF(BTRIM(display_name), ''), username) \
FROM users \
WHERE id = $1 AND status <> 'DELETED'";

/// Repository port enriching active P2P/SFU call snapshots with verified DB metadata.
#[async_trait]
pub trait ActiveCallsMetadataRepo: Send + Sync + fmt::Debug {
    /// Looks up the peer's clean display name for an active 1-1 P2P call.
    async fn get_peer_display_name(&self, peer_user_id: Uuid) -> Result<Option<String>, AppError>;

    /// Batch-verifies `user_id` membership across `conversation_ids` in a single query (`HRK-W5-03`).
    async fn batch_verify_sfu_rooms(
        &self,
        user_id: Uuid,
        conversation_ids: &[Uuid],
    ) -> Result<HashMap<Uuid, ActiveSfuConversationMeta>, AppError>;
}

/// PostgreSQL-backed [`ActiveCallsMetadataRepo`] using runtime `sqlx::query_as`.
#[derive(Debug, Clone)]
pub struct PgActiveCallsMetadataRepo {
    pool: PgPool,
}

impl PgActiveCallsMetadataRepo {
    /// Creates a new `PostgreSQL` active calls metadata repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl ActiveCallsMetadataRepo for PgActiveCallsMetadataRepo {
    async fn get_peer_display_name(&self, peer_user_id: Uuid) -> Result<Option<String>, AppError> {
        let row: Option<(String,)> = sqlx::query_as(SQL_GET_CALL_PEER_DISPLAY_NAME)
            .bind(peer_user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(row.map(|(name,)| name))
    }

    async fn batch_verify_sfu_rooms(
        &self,
        user_id: Uuid,
        conversation_ids: &[Uuid],
    ) -> Result<HashMap<Uuid, ActiveSfuConversationMeta>, AppError> {
        if conversation_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<(Uuid, String, bool)> = sqlx::query_as(SQL_BATCH_VERIFY_ACTIVE_SFU_ROOMS)
            .bind(user_id)
            .bind(conversation_ids)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx_error)?;
        Ok(rows
            .into_iter()
            .map(|(conversation_id, room_title, sframe_required)| {
                (
                    conversation_id,
                    ActiveSfuConversationMeta {
                        conversation_id,
                        room_title,
                        sframe_required,
                    },
                )
            })
            .collect())
    }
}

/// Deterministic in-memory [`ActiveCallsMetadataRepo`] with query counters for unit tests.
#[derive(Debug, Default)]
pub struct InMemoryActiveCallsMetadataRepo {
    peer_names: Mutex<HashMap<Uuid, String>>,
    sfu_memberships: Mutex<HashMap<(Uuid, Uuid), ActiveSfuConversationMeta>>,
    peer_query_count: AtomicUsize,
    batch_query_count: AtomicUsize,
}

impl InMemoryActiveCallsMetadataRepo {
    /// Creates an empty in-memory metadata repository.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a peer display name for `user_id`.
    pub async fn set_peer_display_name(&self, user_id: Uuid, display_name: &str) {
        self.peer_names
            .lock()
            .await
            .insert(user_id, display_name.to_owned());
    }

    /// Registers `(user_id, conversation_id)` as a verified SFU conversation member.
    pub async fn add_sfu_membership(
        &self,
        user_id: Uuid,
        conversation_id: Uuid,
        room_title: &str,
        sframe_required: bool,
    ) {
        self.sfu_memberships.lock().await.insert(
            (user_id, conversation_id),
            ActiveSfuConversationMeta {
                conversation_id,
                room_title: room_title.to_owned(),
                sframe_required,
            },
        );
    }

    /// Total number of DB queries executed (`peer_name + batch_sfu`).
    #[must_use]
    pub fn total_query_count(&self) -> usize {
        self.peer_query_count
            .load(Ordering::SeqCst)
            .saturating_add(self.batch_query_count.load(Ordering::SeqCst))
    }

    /// Number of SFU batch verification queries executed.
    #[must_use]
    pub fn batch_query_count(&self) -> usize {
        self.batch_query_count.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ActiveCallsMetadataRepo for InMemoryActiveCallsMetadataRepo {
    async fn get_peer_display_name(&self, peer_user_id: Uuid) -> Result<Option<String>, AppError> {
        self.peer_query_count.fetch_add(1, Ordering::SeqCst);
        Ok(self.peer_names.lock().await.get(&peer_user_id).cloned())
    }

    async fn batch_verify_sfu_rooms(
        &self,
        user_id: Uuid,
        conversation_ids: &[Uuid],
    ) -> Result<HashMap<Uuid, ActiveSfuConversationMeta>, AppError> {
        if conversation_ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.batch_query_count.fetch_add(1, Ordering::SeqCst);
        let guard = self.sfu_memberships.lock().await;
        let mut out = HashMap::new();
        for &conv_id in conversation_ids {
            if let Some(meta) = guard.get(&(user_id, conv_id)) {
                out.insert(conv_id, meta.clone());
            }
        }
        Ok(out)
    }
}

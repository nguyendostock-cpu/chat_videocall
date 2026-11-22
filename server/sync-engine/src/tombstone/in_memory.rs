//! Deterministic in-memory [`TombstoneStore`] for unit & integration tests.

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;

use super::domain::{
    EditMessageInput, EditMessageOutcome, PartitionPruneWindow, RevokeMessageInput,
    validate_edit_eligibility, validate_revoke_permission,
};
use super::repo::{RevokeDbCommit, TombstoneStore};
use crate::seq_allocator::MessageKind;
use crate::watermark::StoredTombstoneRow;

/// Record stored inside [`InMemoryTombstoneStore`] for deterministic unit & integration tests.
#[derive(Debug, Clone)]
pub struct InMemoryMessageRecord {
    pub conversation_id: Uuid,
    pub timeline_epoch: u32,
    pub seq_id: u64,
    pub created_at: DateTime<Utc>,
    pub server_msg_id: Uuid,
    pub sender_id: Uuid,
    pub msg_type: MessageKind,
    pub body_text: Option<String>,
    pub media_id: Option<Uuid>,
    pub media_object_key: Option<String>,
    pub media_thumbnail_object_key: Option<String>,
    pub edited_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Default)]
struct InMemoryTombstoneState {
    members: HashMap<(Uuid, Uuid), String>,
    messages: HashMap<(Uuid, u32, u64), InMemoryMessageRecord>,
    revoked_media_ids: HashSet<Uuid>,
    tombstones: HashMap<(Uuid, Uuid), StoredTombstoneRow>,
    next_tombstone_id: i64,
    last_prune_window: Option<PartitionPruneWindow>,
}

/// Deterministic in-memory implementation of [`TombstoneStore`] for unit tests.
#[derive(Debug, Default)]
pub struct InMemoryTombstoneStore {
    state: Mutex<InMemoryTombstoneState>,
}

impl InMemoryTombstoneStore {
    /// Creates an empty in-memory tombstone store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a conversation member with their RBAC role (`OWNER`, `ADMIN`, `MEMBER`).
    pub async fn insert_member(&self, conversation_id: Uuid, user_id: Uuid, role: &str) {
        let mut guard = self.state.lock().await;
        guard
            .members
            .insert((conversation_id, user_id), role.to_owned());
    }

    /// Inserts a message row keyed by `(conversation_id, timeline_epoch, seq_id)`.
    pub async fn insert_message(&self, record: InMemoryMessageRecord) {
        let mut guard = self.state.lock().await;
        let key = (record.conversation_id, record.timeline_epoch, record.seq_id);
        guard.messages.insert(key, record);
    }

    /// Reads back a message row for test assertions.
    pub async fn get_message(
        &self,
        conversation_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Option<InMemoryMessageRecord> {
        let guard = self.state.lock().await;
        guard
            .messages
            .get(&(conversation_id, timeline_epoch, seq_id))
            .cloned()
    }

    /// Returns whether `media_id` has been marked `REVOKED`.
    pub async fn is_media_revoked(&self, media_id: Uuid) -> bool {
        let guard = self.state.lock().await;
        guard.revoked_media_ids.contains(&media_id)
    }

    /// Returns the last partition pruning window exercised by `edit_message_tx` / `revoke_message_tx`.
    pub async fn last_prune_window(&self) -> Option<PartitionPruneWindow> {
        let guard = self.state.lock().await;
        guard.last_prune_window
    }

    /// Returns all persisted tombstones ordered by monotonic `id ASC`.
    pub async fn list_tombstones(&self) -> Vec<StoredTombstoneRow> {
        let guard = self.state.lock().await;
        let mut rows: Vec<StoredTombstoneRow> = guard.tombstones.values().cloned().collect();
        rows.sort_by_key(|row| row.id);
        rows
    }
}

#[async_trait]
impl TombstoneStore for InMemoryTombstoneStore {
    async fn edit_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &EditMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        edit_window_secs: u64,
    ) -> Result<EditMessageOutcome, AppError> {
        let mut guard = self.state.lock().await;
        guard.last_prune_window = Some(window);

        if !guard
            .members
            .contains_key(&(input.conversation_id, actor_user_id))
        {
            return Err(AppError::Forbidden);
        }

        let key = (input.conversation_id, input.timeline_epoch, input.seq_id);
        let msg = guard.messages.get_mut(&key).ok_or(AppError::NotFound)?;
        if msg.server_msg_id != input.server_msg_id || !window.contains(msg.created_at) {
            return Err(AppError::NotFound);
        }

        validate_edit_eligibility(
            actor_user_id,
            msg.sender_id,
            msg.msg_type.as_db_str(),
            msg.created_at,
            msg.revoked_at,
            now,
            edit_window_secs,
        )?;

        msg.body_text = Some(input.new_body_text.clone());
        msg.edited_at = Some(now);

        Ok(EditMessageOutcome {
            conversation_id: msg.conversation_id,
            server_msg_id: msg.server_msg_id,
            new_body_text: input.new_body_text.clone(),
            edited_at: now,
        })
    }

    async fn revoke_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &RevokeMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        _tombstone_expires_at: DateTime<Utc>,
    ) -> Result<RevokeDbCommit, AppError> {
        let mut guard = self.state.lock().await;
        guard.last_prune_window = Some(window);

        let role = guard
            .members
            .get(&(input.conversation_id, actor_user_id))
            .cloned()
            .ok_or(AppError::Forbidden)?;

        let key = (input.conversation_id, input.timeline_epoch, input.seq_id);
        let snapshot = inspect_revocable_message(&guard, key, input.server_msg_id, window)?;
        validate_revoke_permission(actor_user_id, snapshot.sender_id, &role)?;

        if let Some(mid) = snapshot.media_id {
            guard.revoked_media_ids.insert(mid);
        }
        if !snapshot.already_revoked
            && let Some(msg) = guard.messages.get_mut(&key)
        {
            msg.body_text = None;
            msg.media_id = None;
            msg.media_object_key = None;
            msg.media_thumbnail_object_key = None;
            msg.revoked_at = Some(now);
        }

        let tombstone = upsert_in_memory_tombstone(&mut guard, input, actor_user_id, now);
        Ok(RevokeDbCommit {
            tombstone,
            media_keys_to_delete: snapshot.media_keys,
        })
    }
}

struct RevocableMessageSnapshot {
    sender_id: Uuid,
    media_id: Option<Uuid>,
    media_keys: Vec<String>,
    already_revoked: bool,
}

fn inspect_revocable_message(
    guard: &InMemoryTombstoneState,
    key: (Uuid, u32, u64),
    server_msg_id: Uuid,
    window: PartitionPruneWindow,
) -> Result<RevocableMessageSnapshot, AppError> {
    let msg = guard.messages.get(&key).ok_or(AppError::NotFound)?;
    if msg.server_msg_id != server_msg_id || !window.contains(msg.created_at) {
        return Err(AppError::NotFound);
    }
    let mut media_keys = Vec::new();
    if msg.media_id.is_some() {
        if let Some(ref primary) = msg.media_object_key {
            media_keys.push(primary.clone());
        }
        if let Some(ref thumb) = msg.media_thumbnail_object_key {
            media_keys.push(thumb.clone());
        }
    }
    Ok(RevocableMessageSnapshot {
        sender_id: msg.sender_id,
        media_id: msg.media_id,
        media_keys,
        already_revoked: msg.revoked_at.is_some(),
    })
}

fn upsert_in_memory_tombstone(
    guard: &mut InMemoryTombstoneState,
    input: &RevokeMessageInput,
    actor_user_id: Uuid,
    now: DateTime<Utc>,
) -> StoredTombstoneRow {
    let tomb_key = (input.conversation_id, input.server_msg_id);
    if let Some(existing) = guard.tombstones.get(&tomb_key).cloned() {
        return existing;
    }
    guard.next_tombstone_id = guard.next_tombstone_id.saturating_add(1);
    let row = StoredTombstoneRow {
        id: guard.next_tombstone_id,
        conversation_id: input.conversation_id,
        server_msg_id: input.server_msg_id,
        timeline_epoch: i32::try_from(input.timeline_epoch).unwrap_or(1),
        seq_id: i64::try_from(input.seq_id).unwrap_or(1),
        revoked_by: Some(actor_user_id),
        revoked_at: now,
    };
    guard.tombstones.insert(tomb_key, row.clone());
    row
}

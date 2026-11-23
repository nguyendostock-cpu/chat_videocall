//! In-memory mock stores and no-op transport adapters for `ws_dispatch` unit tests.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sync_engine::group_fanout::{GroupFanoutStore, InMemoryGroupFanoutStore};
use chat_sync_engine::seq_allocator::{
    AllocateMessageInput, AllocatedMessage, IdempotencyRecord, SeqStore,
};
use chat_sync_engine::tombstone::{
    EditMessageInput, EditMessageOutcome, InMemoryTombstoneStore, PartitionPruneWindow,
    RevokeDbCommit, RevokeMessageInput, TombstoneStore,
};
use chat_sync_engine::watermark::{
    LateralInlineTarget, NormalizedReadCursor, StoredMessageRow, StoredTombstoneRow,
    UserConversationState, WatermarkStore,
};

use crate::push::{PushHttpTransport, PushTransportRequest};

#[derive(Debug, Default)]
pub(super) struct MockSeqStore {
    next_seq: Mutex<HashMap<Uuid, u64>>,
    idem: Mutex<HashMap<(Uuid, Uuid, Uuid), IdempotencyRecord>>,
}

#[async_trait]
impl SeqStore for MockSeqStore {
    async fn lookup_idempotency(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        client_msg_id: Uuid,
    ) -> Result<Option<IdempotencyRecord>, AppError> {
        Ok(self
            .idem
            .lock()
            .await
            .get(&(conversation_id, sender_id, client_msg_id))
            .cloned())
    }

    async fn allocate_under_lock(
        &self,
        input: &AllocateMessageInput,
        server_msg_id: Uuid,
        now: DateTime<Utc>,
        _expires_at: DateTime<Utc>,
    ) -> Result<AllocatedMessage, AppError> {
        let mut seqs = self.next_seq.lock().await;
        let entry = seqs.entry(input.conversation_id).or_insert(0);
        *entry += 1;
        let seq_id = *entry;
        self.idem.lock().await.insert(
            (input.conversation_id, input.sender_id, input.client_msg_id),
            IdempotencyRecord {
                conversation_id: input.conversation_id,
                sender_id: input.sender_id,
                client_msg_id: input.client_msg_id,
                server_msg_id,
                timeline_epoch: 1,
                seq_id: i64::try_from(seq_id).unwrap(),
                msg_created_at: now,
            },
        );
        Ok(AllocatedMessage {
            conversation_id: input.conversation_id,
            client_msg_id: input.client_msg_id,
            server_msg_id,
            timeline_epoch: 1,
            seq_id,
            created_at: now,
            is_duplicate: false,
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct MockWatermarkStore {
    read_updates: Mutex<Vec<(Uuid, Vec<NormalizedReadCursor>)>>,
}

#[async_trait]
impl WatermarkStore for MockWatermarkStore {
    async fn fetch_user_conversations(
        &self,
        _user_id: Uuid,
    ) -> Result<Vec<UserConversationState>, AppError> {
        Ok(Vec::new())
    }

    async fn fetch_inline_messages_lateral(
        &self,
        _targets: &[LateralInlineTarget],
        _per_room_limit: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        Ok(Vec::new())
    }

    async fn fetch_tombstones_since(
        &self,
        _conversation_ids: &[Uuid],
        _last_tombstone_id: u64,
    ) -> Result<Vec<StoredTombstoneRow>, AppError> {
        Ok(Vec::new())
    }

    async fn fetch_edited_messages_since(
        &self,
        _conversation_ids: &[Uuid],
        _since_utc: DateTime<Utc>,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        Ok(Vec::new())
    }

    async fn apply_sorted_read_acks(
        &self,
        user_id: Uuid,
        sorted_cursors: &[NormalizedReadCursor],
    ) -> Result<u64, AppError> {
        self.read_updates
            .lock()
            .await
            .push((user_id, sorted_cursors.to_vec()));
        Ok(sorted_cursors.len() as u64)
    }

    async fn is_conversation_member(
        &self,
        _conversation_id: Uuid,
        _user_id: Uuid,
    ) -> Result<bool, AppError> {
        Ok(true)
    }

    async fn fetch_delta_range_rows(
        &self,
        _conversation_id: Uuid,
        _timeline_epoch: u32,
        _from_seq_inclusive: u64,
        _to_seq_inclusive: u64,
        _limit_plus_one: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        Ok(Vec::new())
    }
}

#[derive(Debug, Clone)]
pub(super) struct SharedTombstoneStore(pub(super) Arc<InMemoryTombstoneStore>);

#[async_trait]
impl TombstoneStore for SharedTombstoneStore {
    async fn edit_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &EditMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        edit_window_secs: u64,
    ) -> Result<EditMessageOutcome, AppError> {
        self.0
            .edit_message_tx(actor_user_id, input, window, now, edit_window_secs)
            .await
    }

    async fn revoke_message_tx(
        &self,
        actor_user_id: Uuid,
        input: &RevokeMessageInput,
        window: PartitionPruneWindow,
        now: DateTime<Utc>,
        tombstone_expires_at: DateTime<Utc>,
    ) -> Result<RevokeDbCommit, AppError> {
        self.0
            .revoke_message_tx(actor_user_id, input, window, now, tombstone_expires_at)
            .await
    }
}

#[derive(Debug, Clone)]
pub(super) struct SharedFanoutStore(pub(super) Arc<InMemoryGroupFanoutStore>);

#[async_trait]
impl GroupFanoutStore for SharedFanoutStore {
    async fn fetch_member_ids(&self, conversation_id: Uuid) -> Result<Vec<Uuid>, AppError> {
        self.0.fetch_member_ids(conversation_id).await
    }

    async fn advance_sender_read_cursor(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Result<(), AppError> {
        self.0
            .advance_sender_read_cursor(conversation_id, sender_id, timeline_epoch, seq_id)
            .await
    }
}

#[derive(Debug, Default)]
pub(super) struct NoopPushTransport;

#[async_trait]
impl PushHttpTransport for NoopPushTransport {
    async fn send(&self, _request: &PushTransportRequest) -> Result<(), AppError> {
        Ok(())
    }
}

//! Mock watermark store and fixture builders for `watermark` unit tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

use super::super::{
    LateralInlineTarget, NormalizedReadCursor, StoredMessageRow, StoredTombstoneRow,
    UserConversationState, WatermarkStore,
};

#[derive(Debug, Default)]
pub(super) struct MockWatermarkStore {
    pub(super) conversations: Vec<UserConversationState>,
    pub(super) messages: Vec<StoredMessageRow>,
    pub(super) tombstones: Vec<StoredTombstoneRow>,
    pub(super) lateral_calls: AtomicUsize,
    pub(super) last_lateral_target_count: Mutex<usize>,
    pub(super) last_lateral_target_ids: Mutex<Vec<Uuid>>,
    pub(super) last_edit_since_ms: Mutex<Option<i64>>,
    pub(super) recorded_read_acks: Mutex<Vec<NormalizedReadCursor>>,
}

#[async_trait]
impl WatermarkStore for Arc<MockWatermarkStore> {
    async fn fetch_user_conversations(
        &self,
        _user_id: Uuid,
    ) -> Result<Vec<UserConversationState>, AppError> {
        Ok(self.conversations.clone())
    }

    async fn fetch_inline_messages_lateral(
        &self,
        targets: &[LateralInlineTarget],
        per_room_limit: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        self.lateral_calls.fetch_add(1, Ordering::SeqCst);
        *self.last_lateral_target_count.lock().await = targets.len();
        *self.last_lateral_target_ids.lock().await =
            targets.iter().map(|t| t.conversation_id).collect();

        let mut result = Vec::new();
        let limit = usize::try_from(per_room_limit).unwrap();
        for target in targets {
            let mut room_msgs: Vec<StoredMessageRow> = self
                .messages
                .iter()
                .filter(|m| {
                    m.conversation_id == target.conversation_id
                        && u32::try_from(m.timeline_epoch).unwrap() == target.timeline_epoch
                        && u64::try_from(m.seq_id).unwrap() > target.local_last_seq
                })
                .cloned()
                .collect();
            room_msgs.sort_by_key(|m| m.seq_id);
            room_msgs.truncate(limit);
            result.extend(room_msgs);
        }
        Ok(result)
    }

    async fn fetch_tombstones_since(
        &self,
        conversation_ids: &[Uuid],
        last_tombstone_id: u64,
    ) -> Result<Vec<StoredTombstoneRow>, AppError> {
        let mut rows: Vec<StoredTombstoneRow> = self
            .tombstones
            .iter()
            .filter(|t| {
                conversation_ids.contains(&t.conversation_id)
                    && u64::try_from(t.id).unwrap() > last_tombstone_id
            })
            .cloned()
            .collect();
        rows.sort_by_key(|t| t.id);
        Ok(rows)
    }

    async fn fetch_edited_messages_since(
        &self,
        conversation_ids: &[Uuid],
        since_utc: DateTime<Utc>,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        *self.last_edit_since_ms.lock().await = Some(since_utc.timestamp_millis());
        let mut rows: Vec<StoredMessageRow> = self
            .messages
            .iter()
            .filter(|m| {
                conversation_ids.contains(&m.conversation_id)
                    && m.revoked_at.is_none()
                    && m.edited_at.is_some_and(|edited| edited >= since_utc)
            })
            .cloned()
            .collect();
        rows.sort_by_key(|m| (m.edited_at, m.seq_id));
        Ok(rows)
    }

    async fn apply_sorted_read_acks(
        &self,
        _user_id: Uuid,
        sorted_cursors: &[NormalizedReadCursor],
    ) -> Result<u64, AppError> {
        *self.recorded_read_acks.lock().await = sorted_cursors.to_vec();
        Ok(u64::try_from(sorted_cursors.len()).unwrap())
    }

    async fn is_conversation_member(
        &self,
        conversation_id: Uuid,
        _user_id: Uuid,
    ) -> Result<bool, AppError> {
        Ok(self
            .conversations
            .iter()
            .any(|c| c.conversation_id == conversation_id))
    }

    async fn fetch_delta_range_rows(
        &self,
        conversation_id: Uuid,
        timeline_epoch: u32,
        from_seq_inclusive: u64,
        to_seq_inclusive: u64,
        limit_plus_one: u32,
    ) -> Result<Vec<StoredMessageRow>, AppError> {
        let mut rows: Vec<StoredMessageRow> = self
            .messages
            .iter()
            .filter(|m| {
                let seq = u64::try_from(m.seq_id).unwrap();
                m.conversation_id == conversation_id
                    && u32::try_from(m.timeline_epoch).unwrap() == timeline_epoch
                    && seq >= from_seq_inclusive
                    && (to_seq_inclusive == 0 || seq <= to_seq_inclusive)
            })
            .cloned()
            .collect();
        rows.sort_by_key(|m| m.seq_id);
        rows.truncate(usize::try_from(limit_plus_one).unwrap());
        Ok(rows)
    }
}

pub(super) fn make_message_row(
    conv_id: Uuid,
    epoch: i32,
    seq_id: i64,
    created_at: DateTime<Utc>,
    edited_at: Option<DateTime<Utc>>,
) -> StoredMessageRow {
    StoredMessageRow {
        server_msg_id: Uuid::now_v7(),
        client_msg_id: Uuid::now_v7(),
        conversation_id: conv_id,
        timeline_epoch: epoch,
        seq_id,
        sender_id: Uuid::now_v7(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(format!("msg-{seq_id}")),
        e2ee_ciphertext: None,
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        created_at,
        edited_at,
        revoked_at: None,
        media_file_name: None,
        media_mime_type: None,
        media_size_bytes: None,
        media_width: None,
        media_height: None,
        media_has_thumbnail: None,
    }
}

pub(super) fn make_conv_state(
    conv_id: Uuid,
    head_seq_id: i64,
    min_retained_seq_id: i64,
    last_message_at: DateTime<Utc>,
    last_read_seq_id: i64,
) -> UserConversationState {
    UserConversationState {
        conversation_id: conv_id,
        head_seq_id,
        min_retained_seq_id,
        timeline_epoch: 1,
        last_message_at: Some(last_message_at),
        last_read_seq_id,
        last_read_epoch: 1,
    }
}

pub(super) fn make_tombstone_row(
    id: i64,
    conv_id: Uuid,
    seq_id: i64,
    revoked_at: DateTime<Utc>,
) -> StoredTombstoneRow {
    StoredTombstoneRow {
        id,
        conversation_id: conv_id,
        server_msg_id: Uuid::now_v7(),
        timeline_epoch: 1,
        seq_id,
        revoked_by: Some(Uuid::now_v7()),
        revoked_at,
    }
}

pub(super) fn room_watermark(conv_id: Uuid, local_last_seq: u64) -> proto::RoomWatermark {
    proto::RoomWatermark {
        conversation_id: conv_id.to_string(),
        client_epoch: 1,
        local_last_seq,
    }
}

pub(super) fn delta_req(conv_id: Uuid, from_seq: u64, limit: u32) -> proto::FetchDeltaRangeRequest {
    proto::FetchDeltaRangeRequest {
        conversation_id: conv_id.to_string(),
        timeline_epoch: 1,
        from_seq_inclusive: from_seq,
        to_seq_inclusive: 0,
        limit,
    }
}

pub(super) fn build_15_hot_rooms(
    base_ts: DateTime<Utc>,
) -> (
    Vec<UserConversationState>,
    Vec<StoredMessageRow>,
    Vec<proto::RoomWatermark>,
    Vec<Uuid>,
) {
    let mut conversations = Vec::new();
    let mut messages = Vec::new();
    let mut client_rooms = Vec::new();
    let mut expected_top_10 = Vec::new();

    for idx in 0..15_i64 {
        let conv_id = Uuid::from_u128(100 + u128::try_from(idx).unwrap());
        let ts = base_ts + Duration::minutes(idx);
        conversations.push(make_conv_state(conv_id, 5, 1, ts, 2));
        for seq in 3..=5 {
            messages.push(make_message_row(conv_id, 1, seq, ts, None));
        }
        client_rooms.push(room_watermark(conv_id, 2));
        if idx >= 5 {
            expected_top_10.push(conv_id);
        }
    }
    expected_top_10.reverse();
    (conversations, messages, client_rooms, expected_top_10)
}

pub(super) fn build_lookback_store(
    now: DateTime<Utc>,
    conv_kept: Uuid,
    conv_discovered: Uuid,
) -> Arc<MockWatermarkStore> {
    Arc::new(MockWatermarkStore {
        conversations: vec![
            make_conv_state(conv_kept, 20, 21, now - Duration::days(35), 20),
            make_conv_state(conv_discovered, 3, 1, now, 0),
        ],
        messages: vec![
            make_message_row(
                conv_kept,
                1,
                18,
                now - Duration::hours(2),
                Some(now - Duration::seconds(4)),
            ),
            make_message_row(
                conv_kept,
                1,
                17,
                now - Duration::hours(3),
                Some(now - Duration::seconds(10)),
            ),
        ],
        tombstones: vec![
            make_tombstone_row(40, conv_kept, 10, now - Duration::minutes(5)),
            make_tombstone_row(45, conv_kept, 12, now - Duration::seconds(2)),
        ],
        ..MockWatermarkStore::default()
    })
}

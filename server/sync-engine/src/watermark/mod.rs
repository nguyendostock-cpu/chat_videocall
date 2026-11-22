//! Batched watermark sync evaluator, single `JOIN LATERAL` inline cap, `BatchReadAck` deadlock
//! prevention, and paginated `FetchDeltaRange` (`WP-01`, `US-013`, `US-014`).
//!
//! Enforces all Gate 2 architectural invariants:
//! - Max 500 rooms per `SyncWatermarksRequest` (`Guardrail #1`).
//! - Exact 4-branch `min_retained_seq_id` state machine (`UP_TO_DATE`, `DELTA_AVAILABLE`,
//!   `SYNC_GAP_EXPIRED`, `TIMELINE_EPOCH_RESET`) with 0 false alarms on rooms idle > 30 days.
//! - Monotonic `last_tombstone_id` (`message_tombstones.id`) + `removed_conversation_ids` (`HRK-G2-02`).
//! - Offline edited message sync via `last_edit_cursor_ms` with `>= 5000ms` safety lookback window
//!   backed by `idx_messages_conv_edited` (`BLK-G2-03`).
//! - Single `JOIN LATERAL` query capped at 10 hottest active rooms for `inline_messages` (`MED-G2-03`).
//! - `BatchReadAck` strictly sorted by `conversation_id ASC` before `UPDATE` (`MED-G2-01`).
//! - `FetchDeltaRange` paginated at `<= 200` messages/batch with strict membership RBAC check.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, TimeZone, Utc};
use sqlx::PgPool;
use tracing::debug;
use uuid::Uuid;

use chat_common::clock::{Clock, SystemClock};
use chat_common::error::AppError;
use chat_proto::v1 as proto;

mod domain;
mod repo;
mod types;

pub use domain::{
    classify_room_sync, compute_edit_lookback_ms, compute_unread_count, normalize_delta_limit,
    normalize_inline_threshold, prepare_sorted_read_cursors, stored_row_to_proto_message,
};
pub use repo::{
    PgWatermarkStore, SQL_CHECK_MEMBERSHIP, SQL_FETCH_DELTA_RANGE, SQL_FETCH_EDITED_MESSAGES_SINCE,
    SQL_FETCH_INLINE_MESSAGES_LATERAL, SQL_FETCH_TOMBSTONES_SINCE, SQL_FETCH_USER_CONVERSATIONS,
    SQL_UPDATE_MEMBER_READ_CURSOR, WatermarkStore,
};
pub use types::{
    DEFAULT_DELTA_PAGE_LIMIT, DEFAULT_INLINE_DELTA_THRESHOLD, EDIT_CURSOR_LOOKBACK_MS,
    LateralInlineTarget, MAX_DELTA_PAGE_LIMIT, MAX_EDITED_MESSAGES_PER_SYNC,
    MAX_INLINE_DELTA_THRESHOLD, MAX_INLINE_HOT_ROOMS, MAX_READ_ACK_CURSORS,
    MAX_TOMBSTONES_PER_SYNC, MAX_WATERMARK_ROOMS, NormalizedReadCursor, StoredMessageRow,
    StoredTombstoneRow, UserConversationState,
};

use domain::{
    build_room_statuses, compute_membership_diff, evaluate_requested_rooms, group_messages_by_conv,
    parse_client_watermarks, parse_delta_range_request, select_hottest_lateral_targets,
    stored_tombstone_to_proto,
};
use types::EvaluatedRoom;

/// Core Batched Watermark Sync, `BatchReadAck`, and `FetchDeltaRange` service.
#[derive(Debug)]
pub struct WatermarkSyncService<S: WatermarkStore> {
    store: S,
    clock: Arc<dyn Clock>,
}

impl WatermarkSyncService<PgWatermarkStore> {
    /// Convenience constructor backed by `PgPool` and [`SystemClock`].
    #[must_use]
    pub fn from_pool(pool: PgPool) -> Self {
        Self::new(PgWatermarkStore::new(pool), Arc::new(SystemClock))
    }
}

impl<S: WatermarkStore> WatermarkSyncService<S> {
    /// Creates a watermark sync service with an explicit store and injectable [`Clock`].
    #[must_use]
    pub fn new(store: S, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock }
    }

    /// Evaluates a single batched [`proto::SyncWatermarksRequest`] (up to 500 rooms).
    pub async fn sync_watermarks(
        &self,
        user_id: Uuid,
        req: &proto::SyncWatermarksRequest,
    ) -> Result<proto::SyncWatermarksResponse, AppError> {
        if req.rooms.len() > MAX_WATERMARK_ROOMS {
            return Err(AppError::InvalidInput {
                message: format!(
                    "SyncWatermarksRequest exceeds maximum {MAX_WATERMARK_ROOMS} rooms"
                ),
            });
        }

        let client_rooms = parse_client_watermarks(&req.rooms)?;
        let inline_threshold = normalize_inline_threshold(req.inline_delta_threshold);

        let server_convs = self.store.fetch_user_conversations(user_id).await?;
        let server_by_id: HashMap<Uuid, &UserConversationState> = server_convs
            .iter()
            .map(|row| (row.conversation_id, row))
            .collect();
        let active_conv_ids: Vec<Uuid> =
            server_convs.iter().map(|row| row.conversation_id).collect();

        let (discovered_conversation_ids, removed_conversation_ids) =
            compute_membership_diff(&client_rooms, &server_convs, &server_by_id);

        let evaluated = evaluate_requested_rooms(&client_rooms, &server_by_id)?;
        record_sync_metrics(&evaluated);

        let (mut inline_by_conv, lateral_set) = self
            .fetch_inline_messages(&evaluated, &server_by_id, inline_threshold)
            .await?;
        let (tombstones, server_tombstone_id) = self
            .fetch_tombstones(&active_conv_ids, req.last_tombstone_id)
            .await?;
        let (edited_messages, server_edit_cursor_ms) = self
            .fetch_edited_messages(&active_conv_ids, req.last_edit_cursor_ms)
            .await?;

        let statuses = build_room_statuses(&evaluated, &mut inline_by_conv, &lateral_set);

        debug!(
            service = "sync-engine",
            user_id = %user_id,
            requested_rooms = client_rooms.len(),
            inline_rooms = lateral_set.len(),
            tombstones = tombstones.len(),
            edited = edited_messages.len(),
            removed = removed_conversation_ids.len(),
            "completed batched watermark sync"
        );

        Ok(proto::SyncWatermarksResponse {
            statuses,
            tombstones,
            server_tombstone_id,
            discovered_conversation_ids,
            removed_conversation_ids,
            edited_messages,
            server_edit_cursor_ms,
        })
    }

    /// Processes [`proto::BatchReadAck`] by sorting `conversation_id ASC` before DB `UPDATE`
    /// to eliminate cross-room deadlocks (`MED-G2-01`).
    pub async fn batch_read_ack(
        &self,
        user_id: Uuid,
        req: &proto::BatchReadAck,
    ) -> Result<u64, AppError> {
        let sorted = prepare_sorted_read_cursors(&req.cursors)?;
        if sorted.is_empty() {
            return Ok(0);
        }
        self.store.apply_sorted_read_acks(user_id, &sorted).await
    }

    /// Fetches a paginated batch (`<= 200` messages) for gap-fill or snapshot recovery.
    pub async fn fetch_delta_range(
        &self,
        user_id: Uuid,
        req: &proto::FetchDeltaRangeRequest,
    ) -> Result<proto::DeltaBatch, AppError> {
        let parsed = parse_delta_range_request(req)?;
        if !self
            .store
            .is_conversation_member(parsed.conversation_id, user_id)
            .await?
        {
            return Err(AppError::Forbidden);
        }

        let rows = self
            .store
            .fetch_delta_range_rows(
                parsed.conversation_id,
                parsed.timeline_epoch,
                parsed.from_seq_inclusive,
                parsed.to_seq_inclusive,
                parsed.limit.saturating_add(1),
            )
            .await?;

        let limit_usize = usize::try_from(parsed.limit).unwrap_or(MAX_DELTA_PAGE_LIMIT as usize);
        let has_more = rows.len() > limit_usize;
        let messages: Vec<proto::MessageItem> = rows
            .iter()
            .take(limit_usize)
            .map(stored_row_to_proto_message)
            .collect::<Result<Vec<_>, _>>()?;
        let next_from_seq = messages
            .last()
            .map_or(parsed.from_seq_inclusive, |m| m.seq_id.saturating_add(1));

        Ok(proto::DeltaBatch {
            conversation_id: parsed.conversation_id.to_string(),
            timeline_epoch: parsed.timeline_epoch,
            messages,
            next_from_seq,
            has_more,
        })
    }

    async fn fetch_inline_messages(
        &self,
        evaluated: &[EvaluatedRoom],
        server_by_id: &HashMap<Uuid, &UserConversationState>,
        inline_threshold: u32,
    ) -> Result<(HashMap<Uuid, Vec<proto::MessageItem>>, HashSet<Uuid>), AppError> {
        let lateral_targets = select_hottest_lateral_targets(evaluated, server_by_id);
        let inline_rows = if lateral_targets.is_empty() {
            Vec::new()
        } else {
            self.store
                .fetch_inline_messages_lateral(&lateral_targets, inline_threshold)
                .await?
        };
        let inline_by_conv = group_messages_by_conv(&inline_rows)?;
        let lateral_set = lateral_targets
            .iter()
            .map(|target| target.conversation_id)
            .collect();
        Ok((inline_by_conv, lateral_set))
    }

    async fn fetch_tombstones(
        &self,
        active_conv_ids: &[Uuid],
        last_tombstone_id: u64,
    ) -> Result<(Vec<proto::RevocationTombstone>, u64), AppError> {
        let rows = self
            .store
            .fetch_tombstones_since(active_conv_ids, last_tombstone_id)
            .await?;
        let tombstones: Vec<proto::RevocationTombstone> = rows
            .iter()
            .map(stored_tombstone_to_proto)
            .collect::<Result<Vec<_>, _>>()?;
        let server_tombstone_id = tombstones
            .last()
            .map_or(last_tombstone_id, |t| t.tombstone_id.max(last_tombstone_id));
        Ok((tombstones, server_tombstone_id))
    }

    async fn fetch_edited_messages(
        &self,
        active_conv_ids: &[Uuid],
        last_edit_cursor_ms: i64,
    ) -> Result<(Vec<proto::MessageItem>, i64), AppError> {
        let lookback_ms = compute_edit_lookback_ms(last_edit_cursor_ms);
        let edit_since_utc = Utc
            .timestamp_millis_opt(lookback_ms)
            .single()
            .unwrap_or(DateTime::UNIX_EPOCH);
        let edited_rows = self
            .store
            .fetch_edited_messages_since(active_conv_ids, edit_since_utc)
            .await?;
        let edited_messages: Vec<proto::MessageItem> = edited_rows
            .iter()
            .map(stored_row_to_proto_message)
            .collect::<Result<Vec<_>, _>>()?;
        let max_edited_ms = edited_messages
            .iter()
            .map(|m| m.edited_at_ms)
            .max()
            .unwrap_or(0);
        let server_edit_cursor_ms = self.clock.now_unix_millis().max(max_edited_ms);
        Ok((edited_messages, server_edit_cursor_ms))
    }
}

fn record_sync_metrics(evaluated: &[EvaluatedRoom]) {
    for room in evaluated {
        match room.directive {
            proto::SyncDirective::SyncGapExpired => {
                metrics::counter!("sync_gap_expired_total").increment(1);
            }
            proto::SyncDirective::TimelineEpochReset => {
                metrics::counter!("timeline_epoch_reset_total").increment(1);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;

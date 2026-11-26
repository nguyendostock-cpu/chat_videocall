//! Per-room 4-branch sync execution (`UP_TO_DATE`, `DELTA_AVAILABLE`, `SYNC_GAP_EXPIRED`,
//! `TIMELINE_EPOCH_RESET`) and paginated `FetchDeltaRange` pulling.

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use tracing::info;

use crate::storage::SyncStateRow;
use crate::transport::{CoreErrorCode, SdkEvent, TimelineMarkerKind, TransportError, WsTransport};

use super::WatermarkSyncEngine;
use super::domain::{
    DEFAULT_FETCH_DELTA_LIMIT, RoomSyncPlan, SyncSummary, needs_delta_pull, plan_room_sync,
};

const MAX_DELTA_PAGES_GUARD: usize = 1_000;

impl WatermarkSyncEngine {
    /// Pulls missing messages for a live `seq_id` gap detected by [`Self::apply_live_message`],
    /// persists them into `SQLite` (emitting `SdkEvent::MessageUpserted`), and advances `sync_state`.
    pub async fn fill_live_gap<T: WsTransport>(
        &self,
        transport: &T,
        req: &proto::FetchDeltaRangeRequest,
        live_seq_id: u64,
        now_ms: i64,
    ) -> Result<usize, TransportError> {
        let (pulled, highest_pulled) = self
            .pull_delta_range(
                transport,
                &req.conversation_id,
                req.timeline_epoch,
                req.from_seq_inclusive,
                req.to_seq_inclusive,
            )
            .await?;
        let target_seq = live_seq_id.max(highest_pulled);
        self.advance_sync_after_gap_fill(
            &req.conversation_id,
            req.timeline_epoch,
            target_seq,
            now_ms,
        )
        .await?;
        Ok(pulled)
    }

    async fn advance_sync_after_gap_fill(
        &self,
        conversation_id: &str,
        timeline_epoch: u32,
        target_seq: u64,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        let prev = self
            .storage
            .reader()
            .get_sync_state(conversation_id)
            .await?;
        let epoch_i64 = i64::from(timeline_epoch);
        let next_seq_i64 = i64::try_from(target_seq).unwrap_or(i64::MAX);
        let effective_seq = match prev {
            Some(row) if row.timeline_epoch == epoch_i64 => row.local_last_seq.max(next_seq_i64),
            _ => next_seq_i64,
        };
        self.storage
            .writer()
            .upsert_sync_state(SyncStateRow {
                conversation_id: conversation_id.to_owned(),
                timeline_epoch: epoch_i64,
                local_last_seq: effective_seq,
                gap_fill_from_seq: None,
                gap_fill_to_seq: None,
                sync_status: "IDLE".to_owned(),
                last_synced_at_ms: now_ms,
            })
            .await?;
        if let Some(mut conv) = self.get_conversation_row(conversation_id).await? {
            let mut changed = false;
            if conv.current_epoch == epoch_i64 && effective_seq > conv.server_head_seq {
                conv.server_head_seq = effective_seq;
                changed = true;
            }
            let prev_preview = conv.last_message_preview.clone();
            let prev_ts = conv.last_message_at_ms;
            self.refresh_preview_from_latest_stored(&mut conv).await?;
            if conv.last_message_preview != prev_preview || conv.last_message_at_ms != prev_ts {
                changed = true;
            }
            if changed {
                conv.updated_at_ms = now_ms;
                self.storage.writer().upsert_conversation(conv).await?;
                self.emit_event(SdkEvent::ConversationUpserted {
                    conversation_id: conversation_id.to_owned(),
                });
            }
        }
        Ok(())
    }

    pub(super) async fn process_room_status<T: WsTransport>(
        &self,
        transport: &T,
        status: proto::RoomSyncStatus,
        now_ms: i64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        self.ensure_conversation_exists(&status.conversation_id, status.server_epoch, now_ms)
            .await?;

        let existing_local_seq = self
            .storage
            .reader()
            .get_sync_state(&status.conversation_id)
            .await?
            .as_ref()
            .and_then(|s| u64::try_from(s.local_last_seq).ok())
            .unwrap_or(0);

        match plan_room_sync(&status, existing_local_seq) {
            RoomSyncPlan::UpToDate { local_last_seq } => {
                self.update_room_sync_and_header(&status, local_last_seq, "IDLE", now_ms)
                    .await
            }
            RoomSyncPlan::DeltaAvailable {
                initial_cursor,
                min_pull_floor,
            } => {
                self.handle_delta_available(
                    transport,
                    &status,
                    initial_cursor,
                    min_pull_floor,
                    now_ms,
                    summary,
                )
                .await
            }
            RoomSyncPlan::SyncGapExpired {
                marker_seq,
                min_pull_floor,
            } => {
                self.handle_sync_gap_expired(
                    transport,
                    &status,
                    marker_seq,
                    min_pull_floor,
                    now_ms,
                    summary,
                )
                .await
            }
            RoomSyncPlan::TimelineEpochReset {
                initial_cursor,
                min_pull_floor,
            } => {
                self.handle_epoch_reset(
                    transport,
                    &status,
                    initial_cursor,
                    min_pull_floor,
                    now_ms,
                    summary,
                )
                .await
            }
        }
    }

    async fn handle_delta_available<T: WsTransport>(
        &self,
        transport: &T,
        status: &proto::RoomSyncStatus,
        initial_cursor: u64,
        min_pull_floor: u64,
        now_ms: i64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        let cursor_seq = self
            .apply_inline_and_pull_remaining(
                transport,
                status,
                initial_cursor,
                min_pull_floor,
                summary,
            )
            .await?;
        self.update_room_sync_and_header(status, cursor_seq, "IDLE", now_ms)
            .await
    }

    async fn handle_sync_gap_expired<T: WsTransport>(
        &self,
        transport: &T,
        status: &proto::RoomSyncStatus,
        marker_seq: u64,
        min_pull_floor: u64,
        now_ms: i64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        let inserted = self
            .insert_idempotent_marker(
                &status.conversation_id,
                status.server_epoch,
                marker_seq,
                TimelineMarkerKind::SyncGapExpired,
                now_ms,
            )
            .await?;
        if inserted {
            summary.gap_markers_inserted = summary.gap_markers_inserted.saturating_add(1);
            self.emit_event(SdkEvent::TimelineMarkerInserted {
                conversation_id: status.conversation_id.clone(),
                kind: TimelineMarkerKind::SyncGapExpired,
            });
        }

        let cursor_seq = self
            .apply_inline_and_pull_remaining(transport, status, marker_seq, min_pull_floor, summary)
            .await?;
        self.update_room_sync_and_header(status, cursor_seq, "IDLE", now_ms)
            .await
    }

    async fn handle_epoch_reset<T: WsTransport>(
        &self,
        transport: &T,
        status: &proto::RoomSyncStatus,
        initial_cursor: u64,
        min_pull_floor: u64,
        now_ms: i64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        let inserted = self
            .insert_idempotent_marker(
                &status.conversation_id,
                status.server_epoch,
                0,
                TimelineMarkerKind::EpochReset,
                now_ms,
            )
            .await?;
        if inserted {
            summary.epoch_resets_applied = summary.epoch_resets_applied.saturating_add(1);
            self.emit_event(SdkEvent::TimelineMarkerInserted {
                conversation_id: status.conversation_id.clone(),
                kind: TimelineMarkerKind::EpochReset,
            });
        }

        self.update_room_sync_and_header(status, initial_cursor, "RECOVERING_EPOCH", now_ms)
            .await?;

        let cursor_seq = self
            .apply_inline_and_pull_remaining(
                transport,
                status,
                initial_cursor,
                min_pull_floor,
                summary,
            )
            .await?;

        info!(
            target: "core_sdk::sync::watermark_sync",
            conversation_id = %status.conversation_id,
            new_epoch = status.server_epoch,
            final_local_seq = cursor_seq,
            server_head_seq = status.server_head_seq,
            "completed TIMELINE_EPOCH_RESET recovery"
        );
        self.update_room_sync_and_header(status, cursor_seq, "IDLE", now_ms)
            .await
    }

    async fn apply_inline_and_pull_remaining<T: WsTransport>(
        &self,
        transport: &T,
        status: &proto::RoomSyncStatus,
        initial_cursor: u64,
        min_pull_floor: u64,
        summary: &mut SyncSummary,
    ) -> Result<u64, TransportError> {
        let mut cursor_seq = initial_cursor;
        if !status.inline_messages.is_empty() {
            let outcome = self
                .persist_incoming_messages(&status.conversation_id, &status.inline_messages)
                .await?;
            summary.messages_persisted =
                summary.messages_persisted.saturating_add(outcome.persisted);
            if let Some(max_inline) = status.inline_messages.iter().map(|m| m.seq_id).max() {
                cursor_seq = cursor_seq.max(max_inline);
            }
        }

        if let Some(from_seq) = needs_delta_pull(status, cursor_seq, min_pull_floor) {
            let (pulled, highest) = self
                .pull_delta_range(
                    transport,
                    &status.conversation_id,
                    status.server_epoch,
                    from_seq,
                    status.server_head_seq,
                )
                .await?;
            summary.messages_persisted = summary.messages_persisted.saturating_add(pulled);
            cursor_seq = cursor_seq.max(highest);
        }

        Ok(cursor_seq)
    }

    async fn pull_delta_range<T: WsTransport>(
        &self,
        transport: &T,
        conversation_id: &str,
        timeline_epoch: u32,
        mut from_seq: u64,
        to_seq_inclusive: u64,
    ) -> Result<(usize, u64), TransportError> {
        if to_seq_inclusive > 0 && from_seq > to_seq_inclusive {
            return Ok((0, to_seq_inclusive));
        }

        let mut total_persisted = 0_usize;
        let mut highest_seq = from_seq.saturating_sub(1);

        for _ in 0..MAX_DELTA_PAGES_GUARD {
            let req = proto::FetchDeltaRangeRequest {
                conversation_id: conversation_id.to_owned(),
                timeline_epoch,
                from_seq_inclusive: from_seq,
                to_seq_inclusive,
                limit: DEFAULT_FETCH_DELTA_LIMIT,
            };
            let reply = transport
                .send_request(proto::WirePayload {
                    body: Some(wire_payload::Body::FetchDeltaRangeRequest(req)),
                })
                .await?;
            let Some(wire_payload::Body::DeltaBatch(batch)) = reply.body else {
                return Err(TransportError::new(
                    CoreErrorCode::Internal,
                    "unexpected reply payload for FetchDeltaRangeRequest",
                ));
            };

            if !batch.messages.is_empty() {
                let outcome = self
                    .persist_incoming_messages(conversation_id, &batch.messages)
                    .await?;
                total_persisted = total_persisted.saturating_add(outcome.persisted);
                if let Some(max_seq) = batch.messages.iter().map(|m| m.seq_id).max() {
                    highest_seq = highest_seq.max(max_seq);
                }
            }

            if !batch.has_more {
                break;
            }
            let next_seq = batch.next_from_seq.max(highest_seq.saturating_add(1));
            if next_seq <= from_seq || (to_seq_inclusive > 0 && next_seq > to_seq_inclusive) {
                break;
            }
            from_seq = next_seq;
        }

        Ok((total_persisted, highest_seq))
    }
}

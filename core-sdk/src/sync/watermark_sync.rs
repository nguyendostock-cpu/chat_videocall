//! Batched Watermark Sync Engine: single `zstd`-compressed `SyncWatermarksRequest` for up to 500
//! rooms, gap-fill, idempotent `SYSTEM_SYNC_GAP` & `SYSTEM_EPOCH_RESET` markers (`HRK-G2-02` &
//! `gate-2-critique.md` §5 #3), `removed_conversation_ids`, `edited_messages`, `tombstones`,
//! `MessageItem.system_event`, and `SQLite` partition-key lookup for Edit/Revoke (`BLK-G2-03`).

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use rusqlite::params;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::storage::{
    ConversationMemberRow, ConversationRow, LocalStorage, NewMessageRecord, SyncStateRow,
};
use crate::sync::outbox::SEND_STATUS_SENT;
use crate::transport::{CoreErrorCode, SdkEvent, TimelineMarkerKind, TransportError, WsTransport};

/// `local_meta` key persisting the monotonic `message_tombstones.id` cursor (`HRK-G2-02`).
pub const META_LAST_TOMBSTONE_ID: &str = "last_tombstone_id";
/// `local_meta` key persisting the edit sync cursor in Unix milliseconds (`BLK-G2-03`).
pub const META_LAST_EDIT_CURSOR_MS: &str = "last_edit_cursor_ms";

/// Maximum rooms packed into a single `SyncWatermarksRequest` frame (`api-design.md` §2.2).
pub const MAX_ROOMS_PER_WATERMARK_FRAME: usize = 500;
/// Default `inline_delta_threshold` requested from the server (`MED-G2-03`).
pub const DEFAULT_INLINE_DELTA_THRESHOLD: u32 = 20;
/// Default page size for `FetchDeltaRangeRequest` (`api-design.md` §2.2).
pub const DEFAULT_FETCH_DELTA_LIMIT: u32 = 200;

/// Aggregated statistics from a completed Batched Watermark Sync pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub rooms_synced: usize,
    pub messages_persisted: usize,
    pub edited_applied: usize,
    pub tombstones_applied: usize,
    pub conversations_removed: usize,
    pub gap_markers_inserted: usize,
    pub epoch_resets_applied: usize,
    pub discovered_conversation_ids: Vec<String>,
}

/// Client-side Batched Watermark Sync Engine (`US-011`, `US-013`, `US-014`).
#[derive(Clone)]
pub struct WatermarkSyncEngine {
    storage: LocalStorage,
    event_tx: Option<mpsc::Sender<SdkEvent>>,
}

impl fmt::Debug for WatermarkSyncEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WatermarkSyncEngine")
            .field("has_event_sink", &self.event_tx.is_some())
            .finish_non_exhaustive()
    }
}

impl WatermarkSyncEngine {
    /// Creates a new watermark sync engine backed by `storage`.
    #[must_use]
    pub const fn new(storage: LocalStorage, event_tx: Option<mpsc::Sender<SdkEvent>>) -> Self {
        Self { storage, event_tx }
    }

    /// Reads all local room watermarks + `last_tombstone_id` + `last_edit_cursor_ms` from `SQLite`
    /// and packs them into ONE `SyncWatermarksRequest` frame (`Guardrail #1`).
    pub async fn build_sync_request(&self) -> Result<proto::SyncWatermarksRequest, TransportError> {
        let rooms = self.load_all_room_watermarks().await?;
        let last_tombstone_id = self.read_u64_meta(META_LAST_TOMBSTONE_ID).await?;
        let last_edit_cursor_ms = self.read_i64_meta(META_LAST_EDIT_CURSOR_MS).await?;

        Ok(proto::SyncWatermarksRequest {
            rooms,
            last_tombstone_id,
            inline_delta_threshold: DEFAULT_INLINE_DELTA_THRESHOLD,
            last_edit_cursor_ms,
        })
    }

    /// Sends ONE `SyncWatermarksRequest` (`zstd` compressed by `WsClient` when `>= 1024 B`)
    /// and applies every directive, tombstone, edit, removal, and delta page into `SQLite`.
    pub async fn sync_all<T: WsTransport>(
        &self,
        transport: &T,
        now_ms: i64,
    ) -> Result<SyncSummary, TransportError> {
        let request = self.build_sync_request().await?;
        let reply = transport
            .send_request(proto::WirePayload {
                body: Some(wire_payload::Body::SyncWatermarksRequest(request)),
            })
            .await?;

        let Some(wire_payload::Body::SyncWatermarksResponse(response)) = reply.body else {
            return Err(TransportError::new(
                CoreErrorCode::Internal,
                "unexpected reply payload for SyncWatermarksRequest",
            ));
        };

        self.apply_sync_response(transport, response, now_ms).await
    }

    /// Applies a `SyncWatermarksResponse` into `SQLite` and fetches any required `DeltaBatch` pages.
    pub async fn apply_sync_response<T: WsTransport>(
        &self,
        transport: &T,
        response: proto::SyncWatermarksResponse,
        now_ms: i64,
    ) -> Result<SyncSummary, TransportError> {
        let mut summary = SyncSummary {
            discovered_conversation_ids: response.discovered_conversation_ids,
            ..SyncSummary::default()
        };

        // 1. Removed conversations (kicked or left while offline, HRK-G2-02)
        for removed_id in response.removed_conversation_ids {
            self.storage
                .writer()
                .delete_conversation(&removed_id)
                .await?;
            summary.conversations_removed = summary.conversations_removed.saturating_add(1);
            self.emit_event(SdkEvent::ConversationRemoved {
                conversation_id: removed_id,
            });
        }

        // 2. Revocation tombstones (90-180d retention, removes from FTS5 via trg_messages_au)
        let mut max_tombstone_id = self
            .read_u64_meta(META_LAST_TOMBSTONE_ID)
            .await?
            .max(response.server_tombstone_id);
        for tombstone in &response.tombstones {
            max_tombstone_id = max_tombstone_id.max(tombstone.tombstone_id);
            let changed = self
                .storage
                .writer()
                .revoke_message(
                    &tombstone.conversation_id,
                    &tombstone.server_msg_id,
                    tombstone.revoked_at_ms,
                )
                .await?;
            if changed {
                summary.tombstones_applied = summary.tombstones_applied.saturating_add(1);
            }
            self.emit_event(SdkEvent::MessageRevoked {
                conversation_id: tombstone.conversation_id.clone(),
                server_msg_id: tombstone.server_msg_id.clone(),
            });
        }
        if max_tombstone_id > 0 {
            self.storage
                .writer()
                .set_local_meta(META_LAST_TOMBSTONE_ID, max_tombstone_id.to_string())
                .await?;
        }

        // 3. Offline edited messages (updates SQLite + trg_messages_au re-indexes FTS5, BLK-G2-03)
        for edited in &response.edited_messages {
            if self.apply_edited_item(edited).await? {
                summary.edited_applied = summary.edited_applied.saturating_add(1);
            }
        }
        let prev_edit_cursor = self.read_i64_meta(META_LAST_EDIT_CURSOR_MS).await?;
        let next_edit_cursor = prev_edit_cursor.max(response.server_edit_cursor_ms);
        if next_edit_cursor > prev_edit_cursor {
            self.storage
                .writer()
                .set_local_meta(META_LAST_EDIT_CURSOR_MS, next_edit_cursor.to_string())
                .await?;
        }

        // 4. Per-room deterministic 4-branch sync directives
        for status in response.statuses {
            self.process_room_status(transport, status, now_ms, &mut summary)
                .await?;
            summary.rooms_synced = summary.rooms_synced.saturating_add(1);
        }

        Ok(summary)
    }

    /// Reads `(timeline_epoch, seq_id, created_at_ms)` from `SQLite` to construct a partition-keyed
    /// `EditMessageRequest` (`BLK-G2-03`).
    pub async fn prepare_edit_message_request(
        &self,
        conversation_id: &str,
        server_msg_id: &str,
        new_body_text: String,
    ) -> Result<proto::EditMessageRequest, TransportError> {
        let msg = self
            .storage
            .reader()
            .get_message_by_server_id(conversation_id, server_msg_id)
            .await?
            .ok_or_else(|| {
                TransportError::new(
                    CoreErrorCode::NotFound,
                    "message not found in local SQLite for edit",
                )
            })?;
        let seq_id = msg.seq_id.ok_or_else(|| {
            TransportError::new(
                CoreErrorCode::Conflict,
                "uncommitted message cannot be edited yet",
            )
        })?;
        Ok(proto::EditMessageRequest {
            conversation_id: msg.conversation_id,
            server_msg_id: server_msg_id.to_owned(),
            original_created_at_ms: msg.created_at_ms,
            new_body_text,
            timeline_epoch: u32::try_from(msg.timeline_epoch).unwrap_or(1),
            seq_id: u64::try_from(seq_id).unwrap_or(0),
        })
    }

    /// Reads `(timeline_epoch, seq_id, created_at_ms)` from `SQLite` to construct a partition-keyed
    /// `RevokeMessageRequest` (`BLK-G2-03`).
    pub async fn prepare_revoke_message_request(
        &self,
        conversation_id: &str,
        server_msg_id: &str,
    ) -> Result<proto::RevokeMessageRequest, TransportError> {
        let msg = self
            .storage
            .reader()
            .get_message_by_server_id(conversation_id, server_msg_id)
            .await?
            .ok_or_else(|| {
                TransportError::new(
                    CoreErrorCode::NotFound,
                    "message not found in local SQLite for revoke",
                )
            })?;
        let seq_id = msg.seq_id.ok_or_else(|| {
            TransportError::new(
                CoreErrorCode::Conflict,
                "uncommitted message cannot be revoked yet",
            )
        })?;
        Ok(proto::RevokeMessageRequest {
            conversation_id: msg.conversation_id,
            server_msg_id: server_msg_id.to_owned(),
            original_created_at_ms: msg.created_at_ms,
            timeline_epoch: u32::try_from(msg.timeline_epoch).unwrap_or(1),
            seq_id: u64::try_from(seq_id).unwrap_or(0),
        })
    }

    /// Persists a real-time pushed `MessageItem` (`MessageDeliver`) and returns an optional
    /// `FetchDeltaRangeRequest` if a `seq_id` gap was detected (e.g. local seq `102` -> pushed `105`
    /// returns gap range `[103..=104]`).
    pub async fn apply_live_message(
        &self,
        item: &proto::MessageItem,
        now_ms: i64,
    ) -> Result<Option<proto::FetchDeltaRangeRequest>, TransportError> {
        self.ensure_conversation_exists(&item.conversation_id, item.timeline_epoch, now_ms)
            .await?;
        let prev_state = self
            .storage
            .reader()
            .get_sync_state(&item.conversation_id)
            .await?;

        let _ = self
            .persist_incoming_messages(&item.conversation_id, std::slice::from_ref(item))
            .await?;

        let prev_epoch = prev_state
            .as_ref()
            .and_then(|s| u32::try_from(s.timeline_epoch).ok())
            .unwrap_or(item.timeline_epoch);
        let prev_seq = prev_state
            .as_ref()
            .and_then(|s| u64::try_from(s.local_last_seq).ok())
            .unwrap_or(0);

        if item.timeline_epoch == prev_epoch && item.seq_id > prev_seq.saturating_add(1) {
            let gap_from = prev_seq.saturating_add(1);
            let gap_to = item.seq_id.saturating_sub(1);
            return Ok(Some(proto::FetchDeltaRangeRequest {
                conversation_id: item.conversation_id.clone(),
                timeline_epoch: item.timeline_epoch,
                from_seq_inclusive: gap_from,
                to_seq_inclusive: gap_to,
                limit: DEFAULT_FETCH_DELTA_LIMIT,
            }));
        }

        let new_seq = if item.timeline_epoch == prev_epoch {
            prev_seq.max(item.seq_id)
        } else {
            item.seq_id
        };
        self.storage
            .writer()
            .upsert_sync_state(SyncStateRow {
                conversation_id: item.conversation_id.clone(),
                timeline_epoch: i64::from(item.timeline_epoch),
                local_last_seq: i64::try_from(new_seq).unwrap_or(i64::MAX),
                gap_fill_from_seq: None,
                gap_fill_to_seq: None,
                sync_status: "IDLE".to_owned(),
                last_synced_at_ms: now_ms,
            })
            .await?;
        Ok(None)
    }

    /// Applies a live `MessageEditedEvent` push frame.
    pub async fn apply_live_edited_event(
        &self,
        evt: &proto::MessageEditedEvent,
    ) -> Result<bool, TransportError> {
        let existing = self
            .storage
            .reader()
            .get_message_by_server_id(&evt.conversation_id, &evt.server_msg_id)
            .await?;
        let Some(row) = existing else {
            return Ok(false);
        };
        if row.revoked_at_ms.is_some()
            || row
                .edited_at_ms
                .is_some_and(|prev| prev >= evt.edited_at_ms)
        {
            return Ok(false);
        }
        let changed = self
            .storage
            .writer()
            .edit_message(
                &evt.conversation_id,
                &evt.server_msg_id,
                &evt.new_body_text,
                evt.edited_at_ms,
            )
            .await?;
        if changed {
            self.emit_event(SdkEvent::MessageUpserted {
                conversation_id: evt.conversation_id.clone(),
                client_msg_id: row.client_msg_id,
                server_msg_id: Some(evt.server_msg_id.clone()),
                seq_id: row.seq_id.and_then(|s| u64::try_from(s).ok()),
                send_status: row.send_status,
            });
        }
        Ok(changed)
    }

    /// Applies a live `MessageRevokedEvent` push frame.
    pub async fn apply_live_revoked_event(
        &self,
        evt: &proto::MessageRevokedEvent,
    ) -> Result<bool, TransportError> {
        let Some(ref tombstone) = evt.tombstone else {
            return Ok(false);
        };
        let changed = self
            .storage
            .writer()
            .revoke_message(
                &tombstone.conversation_id,
                &tombstone.server_msg_id,
                tombstone.revoked_at_ms,
            )
            .await?;
        let prev_cursor = self.read_u64_meta(META_LAST_TOMBSTONE_ID).await?;
        if tombstone.tombstone_id > prev_cursor {
            self.storage
                .writer()
                .set_local_meta(META_LAST_TOMBSTONE_ID, tombstone.tombstone_id.to_string())
                .await?;
        }
        self.emit_event(SdkEvent::MessageRevoked {
            conversation_id: tombstone.conversation_id.clone(),
            server_msg_id: tombstone.server_msg_id.clone(),
        });
        Ok(changed)
    }

    async fn process_room_status<T: WsTransport>(
        &self,
        transport: &T,
        status: proto::RoomSyncStatus,
        now_ms: i64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        self.ensure_conversation_exists(&status.conversation_id, status.server_epoch, now_ms)
            .await?;

        let existing_sync = self
            .storage
            .reader()
            .get_sync_state(&status.conversation_id)
            .await?;
        let existing_local_seq = existing_sync
            .as_ref()
            .and_then(|s| u64::try_from(s.local_last_seq).ok())
            .unwrap_or(0);

        let directive = proto::SyncDirective::try_from(status.directive)
            .unwrap_or(proto::SyncDirective::Unspecified);

        match directive {
            proto::SyncDirective::UpToDate | proto::SyncDirective::Unspecified => {
                // Zero false alarms even for rooms idle past TTL!
                self.update_room_sync_and_header(&status, existing_local_seq, "IDLE", now_ms)
                    .await?;
            }
            proto::SyncDirective::DeltaAvailable => {
                self.handle_delta_available(
                    transport,
                    &status,
                    existing_local_seq,
                    now_ms,
                    summary,
                )
                .await?;
            }
            proto::SyncDirective::SyncGapExpired => {
                self.handle_sync_gap_expired(transport, &status, now_ms, summary)
                    .await?;
            }
            proto::SyncDirective::TimelineEpochReset => {
                self.handle_epoch_reset(transport, &status, now_ms, summary)
                    .await?;
            }
        }

        Ok(())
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
            let count = self
                .persist_incoming_messages(&status.conversation_id, &status.inline_messages)
                .await?;
            summary.messages_persisted = summary.messages_persisted.saturating_add(count);
            if let Some(max_inline) = status.inline_messages.iter().map(|m| m.seq_id).max() {
                cursor_seq = cursor_seq.max(max_inline);
            }
        }

        let can_pull = min_pull_floor <= status.server_head_seq
            && (status.has_more_delta || cursor_seq < status.server_head_seq);
        if can_pull {
            let from_seq = min_pull_floor.max(cursor_seq.saturating_add(1));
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

    async fn handle_delta_available<T: WsTransport>(
        &self,
        transport: &T,
        status: &proto::RoomSyncStatus,
        existing_local_seq: u64,
        now_ms: i64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        let cursor_seq = self
            .apply_inline_and_pull_remaining(
                transport,
                status,
                existing_local_seq,
                existing_local_seq.saturating_add(1),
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
        now_ms: i64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        // HRK-G2-02: deterministic seq_id = min_retained_seq.saturating_sub(1), seq_sub_order = 1
        let marker_seq = status.min_retained_seq.saturating_sub(1);
        let inserted = self
            .insert_idempotent_marker(
                &status.conversation_id,
                status.server_epoch,
                marker_seq,
                "SYSTEM_SYNC_GAP",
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
            .apply_inline_and_pull_remaining(
                transport,
                status,
                marker_seq,
                status.min_retained_seq,
                summary,
            )
            .await?;
        self.update_room_sync_and_header(status, cursor_seq, "IDLE", now_ms)
            .await
    }

    async fn handle_epoch_reset<T: WsTransport>(
        &self,
        transport: &T,
        status: &proto::RoomSyncStatus,
        now_ms: i64,
        summary: &mut SyncSummary,
    ) -> Result<(), TransportError> {
        // HRK-G2-02 & gate-2-critique.md §5 #3:
        // 1) Insert idempotent SYSTEM_EPOCH_RESET at (new_epoch, seq_id = 0, seq_sub_order = 1)
        // 2) Set local_last_seq = min_retained_seq.saturating_sub(1)
        // 3) Continue pulling new epoch messages from min_retained_seq..=server_head_seq
        let inserted = self
            .insert_idempotent_marker(
                &status.conversation_id,
                status.server_epoch,
                0,
                "SYSTEM_EPOCH_RESET",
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

        let initial_cursor = status.min_retained_seq.saturating_sub(1);
        self.update_room_sync_and_header(status, initial_cursor, "RECOVERING_EPOCH", now_ms)
            .await?;

        let cursor_seq = self
            .apply_inline_and_pull_remaining(
                transport,
                status,
                initial_cursor,
                status.min_retained_seq,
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
        let mut pages_guard = 0_usize;

        while pages_guard < 1_000 {
            pages_guard = pages_guard.saturating_add(1);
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
                let persisted = self
                    .persist_incoming_messages(conversation_id, &batch.messages)
                    .await?;
                total_persisted = total_persisted.saturating_add(persisted);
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

    async fn persist_incoming_messages(
        &self,
        conversation_id: &str,
        items: &[proto::MessageItem],
    ) -> Result<usize, TransportError> {
        if items.is_empty() {
            return Ok(0);
        }

        // Preserve existing client_msg_id if a server_msg_id already exists locally so
        // `ON CONFLICT(conversation_id, client_msg_id)` updates cleanly without colliding on
        // `uq_messages_server_msg_id` or `uq_messages_conv_epoch_seq`.
        let existing_client_ids = self
            .lookup_existing_client_ids_by_server_id(conversation_id, items)
            .await?;

        let mut records = Vec::with_capacity(items.len());
        let mut system_events = Vec::new();
        let mut upserted_events = Vec::new();

        for item in items {
            let client_id = existing_client_ids
                .get(&item.server_msg_id)
                .cloned()
                .unwrap_or_else(|| {
                    if item.client_msg_id.is_empty() {
                        item.server_msg_id.clone()
                    } else {
                        item.client_msg_id.clone()
                    }
                });

            let msg_type_str = map_proto_msg_type(item.msg_type);
            let revoked_at = (item.revoked_at_ms > 0).then_some(item.revoked_at_ms);
            let edited_at = (item.edited_at_ms > 0).then_some(item.edited_at_ms);
            let body_text = if revoked_at.is_some() || item.body_text.is_empty() {
                None
            } else {
                Some(item.body_text.clone())
            };
            let media_id = item
                .media
                .as_ref()
                .map(|m| m.media_id.clone())
                .filter(|id| !id.is_empty());

            let metadata_json = build_message_metadata_json(item);

            records.push(NewMessageRecord {
                server_msg_id: (!item.server_msg_id.is_empty()).then(|| item.server_msg_id.clone()),
                client_msg_id: client_id.clone(),
                conversation_id: item.conversation_id.clone(),
                timeline_epoch: i64::from(item.timeline_epoch),
                seq_id: Some(i64::try_from(item.seq_id).unwrap_or(i64::MAX)),
                seq_sub_order: 0,
                sender_id: item.sender_id.clone(),
                msg_type: msg_type_str.to_owned(),
                body_text,
                media_id,
                reply_to_msg_id: (!item.reply_to_msg_id.is_empty())
                    .then(|| item.reply_to_msg_id.clone()),
                metadata_json,
                send_status: SEND_STATUS_SENT.to_owned(),
                edited_at_ms: edited_at,
                revoked_at_ms: revoked_at,
                created_at_ms: item.created_at_ms,
            });

            upserted_events.push(SdkEvent::MessageUpserted {
                conversation_id: item.conversation_id.clone(),
                client_msg_id: client_id,
                server_msg_id: (!item.server_msg_id.is_empty()).then(|| item.server_msg_id.clone()),
                seq_id: Some(item.seq_id),
                send_status: SEND_STATUS_SENT.to_owned(),
            });

            if let Some(ref sys_evt) = item.system_event {
                system_events.push((sys_evt.clone(), item.created_at_ms));
            }
        }

        let persisted = self.storage.writer().upsert_messages_batch(records).await?;
        for ev in upserted_events {
            self.emit_event(ev);
        }
        for (sys_evt, created_at_ms) in system_events {
            self.apply_conversation_event(&sys_evt, created_at_ms)
                .await?;
        }
        Ok(persisted)
    }

    async fn apply_edited_item(&self, item: &proto::MessageItem) -> Result<bool, TransportError> {
        let existing = self
            .storage
            .reader()
            .get_message_by_server_id(&item.conversation_id, &item.server_msg_id)
            .await?;
        let Some(row) = existing else {
            return Ok(false);
        };
        if row.revoked_at_ms.is_some() {
            return Ok(false);
        }
        if item.edited_at_ms <= 0 {
            return Ok(false);
        }
        if row
            .edited_at_ms
            .is_some_and(|prev| prev >= item.edited_at_ms)
        {
            return Ok(false);
        }

        let changed = self
            .storage
            .writer()
            .edit_message(
                &item.conversation_id,
                &item.server_msg_id,
                &item.body_text,
                item.edited_at_ms,
            )
            .await?;
        if changed {
            self.emit_event(SdkEvent::MessageUpserted {
                conversation_id: item.conversation_id.clone(),
                client_msg_id: row.client_msg_id,
                server_msg_id: Some(item.server_msg_id.clone()),
                seq_id: row.seq_id.and_then(|s| u64::try_from(s).ok()),
                send_status: row.send_status,
            });
        }
        Ok(changed)
    }

    async fn apply_conversation_event(
        &self,
        evt: &proto::ConversationEvent,
        event_ts_ms: i64,
    ) -> Result<(), TransportError> {
        match evt.event_kind.as_str() {
            "MEMBER_ADDED" | "ROLE_CHANGED" => {
                if !evt.target_user_id.is_empty() {
                    let role = map_proto_member_role(evt.new_role);
                    self.storage
                        .writer()
                        .upsert_conversation_member(ConversationMemberRow {
                            conversation_id: evt.conversation_id.clone(),
                            user_id: evt.target_user_id.clone(),
                            role: role.to_owned(),
                            joined_at_ms: event_ts_ms,
                        })
                        .await?;
                }
                self.emit_event(SdkEvent::ConversationMembersChanged {
                    conversation_id: evt.conversation_id.clone(),
                });
            }
            "MEMBER_REMOVED" => {
                if !evt.target_user_id.is_empty() {
                    self.storage
                        .writer()
                        .remove_conversation_member(&evt.conversation_id, &evt.target_user_id)
                        .await?;
                }
                self.emit_event(SdkEvent::ConversationMembersChanged {
                    conversation_id: evt.conversation_id.clone(),
                });
            }
            "UPDATED" => {
                if !evt.new_title.is_empty()
                    && let Some(mut conv) = self.get_conversation_row(&evt.conversation_id).await?
                {
                    conv.title = Some(evt.new_title.clone());
                    conv.updated_at_ms = event_ts_ms;
                    self.storage.writer().upsert_conversation(conv).await?;
                    self.emit_event(SdkEvent::ConversationUpserted {
                        conversation_id: evt.conversation_id.clone(),
                    });
                }
            }
            other => {
                debug!(
                    target: "core_sdk::sync::watermark_sync",
                    conversation_id = %evt.conversation_id,
                    event_kind = other,
                    "ignoring unhandled conversation system_event kind"
                );
            }
        }
        Ok(())
    }

    async fn insert_idempotent_marker(
        &self,
        conversation_id: &str,
        timeline_epoch: u32,
        seq_id: u64,
        msg_type: &str,
        now_ms: i64,
    ) -> Result<bool, TransportError> {
        let marker_client_id =
            format!("marker:{msg_type}:{conversation_id}:{timeline_epoch}:{seq_id}");
        let inserted = self
            .storage
            .writer()
            .insert_timeline_marker(NewMessageRecord {
                server_msg_id: None,
                client_msg_id: marker_client_id,
                conversation_id: conversation_id.to_owned(),
                timeline_epoch: i64::from(timeline_epoch),
                seq_id: Some(i64::try_from(seq_id).unwrap_or(i64::MAX)),
                seq_sub_order: 1,
                sender_id: "system".to_owned(),
                msg_type: msg_type.to_owned(),
                body_text: None,
                media_id: None,
                reply_to_msg_id: None,
                metadata_json: "{}".to_owned(),
                send_status: SEND_STATUS_SENT.to_owned(),
                edited_at_ms: None,
                revoked_at_ms: None,
                created_at_ms: now_ms,
            })
            .await?;
        Ok(inserted)
    }

    async fn update_room_sync_and_header(
        &self,
        status: &proto::RoomSyncStatus,
        local_last_seq: u64,
        sync_status: &str,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        self.storage
            .writer()
            .upsert_sync_state(SyncStateRow {
                conversation_id: status.conversation_id.clone(),
                timeline_epoch: i64::from(status.server_epoch),
                local_last_seq: i64::try_from(local_last_seq).unwrap_or(i64::MAX),
                gap_fill_from_seq: None,
                gap_fill_to_seq: None,
                sync_status: sync_status.to_owned(),
                last_synced_at_ms: now_ms,
            })
            .await?;

        if let Some(mut conv) = self.get_conversation_row(&status.conversation_id).await? {
            conv.current_epoch = i64::from(status.server_epoch);
            conv.server_head_seq = i64::try_from(status.server_head_seq).unwrap_or(i64::MAX);
            conv.last_read_seq_id = i64::try_from(status.last_read_seq_id).unwrap_or(i64::MAX);
            conv.unread_count = i64::from(status.unread_count);
            conv.updated_at_ms = now_ms;
            self.storage.writer().upsert_conversation(conv).await?;
        }
        Ok(())
    }

    async fn ensure_conversation_exists(
        &self,
        conversation_id: &str,
        epoch: u32,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        if self.get_conversation_row(conversation_id).await?.is_some() {
            return Ok(());
        }
        self.storage
            .writer()
            .upsert_conversation(ConversationRow {
                id: conversation_id.to_owned(),
                conv_type: "DIRECT".to_owned(),
                title: None,
                avatar_media_id: None,
                my_role: "MEMBER".to_owned(),
                current_epoch: i64::from(epoch.max(1)),
                server_head_seq: 0,
                last_read_seq_id: 0,
                unread_count: 0,
                muted_until_ms: None,
                last_message_preview: None,
                last_message_at_ms: Some(now_ms),
                updated_at_ms: now_ms,
            })
            .await?;
        Ok(())
    }

    async fn get_conversation_row(
        &self,
        conversation_id: &str,
    ) -> Result<Option<ConversationRow>, TransportError> {
        let conv_id = conversation_id.to_owned();
        let row = self
            .storage
            .reader()
            .execute(move |conn| {
                use rusqlite::OptionalExtension as _;
                let res = conn
                    .query_row(
                        "SELECT id, conv_type, title, avatar_media_id, my_role, current_epoch,
                                server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
                                last_message_preview, last_message_at_ms, updated_at_ms
                         FROM conversations
                         WHERE id = ?1",
                        params![conv_id],
                        |r| {
                            Ok(ConversationRow {
                                id: r.get(0)?,
                                conv_type: r.get(1)?,
                                title: r.get(2)?,
                                avatar_media_id: r.get(3)?,
                                my_role: r.get(4)?,
                                current_epoch: r.get(5)?,
                                server_head_seq: r.get(6)?,
                                last_read_seq_id: r.get(7)?,
                                unread_count: r.get(8)?,
                                muted_until_ms: r.get(9)?,
                                last_message_preview: r.get(10)?,
                                last_message_at_ms: r.get(11)?,
                                updated_at_ms: r.get(12)?,
                            })
                        },
                    )
                    .optional()?;
                Ok(res)
            })
            .await?;
        Ok(row)
    }

    async fn load_all_room_watermarks(&self) -> Result<Vec<proto::RoomWatermark>, TransportError> {
        let rooms = self
            .storage
            .reader()
            .execute(move |conn| {
                let mut map: BTreeMap<String, (u32, u64)> = BTreeMap::new();
                {
                    let mut stmt = conn.prepare_cached(
                        "SELECT id, current_epoch FROM conversations ORDER BY id ASC LIMIT ?1",
                    )?;
                    let iter = stmt.query_map(
                        params![i64::try_from(MAX_ROOMS_PER_WATERMARK_FRAME).unwrap_or(500)],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
                    )?;
                    for item in iter {
                        let (id, epoch) = item?;
                        let ep = u32::try_from(epoch.max(1)).unwrap_or(1);
                        map.insert(id, (ep, 0));
                    }
                }
                {
                    let mut stmt = conn.prepare_cached(
                        "SELECT conversation_id, timeline_epoch, local_last_seq FROM sync_state",
                    )?;
                    let iter = stmt.query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                        ))
                    })?;
                    for item in iter {
                        let (id, epoch, seq) = item?;
                        let ep = u32::try_from(epoch.max(1)).unwrap_or(1);
                        let s = u64::try_from(seq.max(0)).unwrap_or(0);
                        map.insert(id, (ep, s));
                    }
                }
                Ok(map
                    .into_iter()
                    .take(MAX_ROOMS_PER_WATERMARK_FRAME)
                    .map(
                        |(conversation_id, (client_epoch, local_last_seq))| proto::RoomWatermark {
                            conversation_id,
                            client_epoch,
                            local_last_seq,
                        },
                    )
                    .collect::<Vec<_>>())
            })
            .await?;
        Ok(rooms)
    }

    async fn lookup_existing_client_ids_by_server_id(
        &self,
        conversation_id: &str,
        items: &[proto::MessageItem],
    ) -> Result<HashMap<String, String>, TransportError> {
        let server_ids: Vec<String> = items
            .iter()
            .filter(|m| !m.server_msg_id.is_empty())
            .map(|m| m.server_msg_id.clone())
            .collect();
        if server_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let conv_id = conversation_id.to_owned();
        let map = self
            .storage
            .reader()
            .execute(move |conn| {
                let mut out = HashMap::new();
                let mut stmt = conn.prepare_cached(
                    "SELECT client_msg_id FROM messages WHERE conversation_id = ?1 AND server_msg_id = ?2",
                )?;
                for srv_id in server_ids {
                    use rusqlite::OptionalExtension as _;
                    if let Some(cli_id) = stmt
                        .query_row(params![conv_id, srv_id], |r| r.get::<_, String>(0))
                        .optional()?
                    {
                        out.insert(srv_id, cli_id);
                    }
                }
                Ok(out)
            })
            .await?;
        Ok(map)
    }

    async fn read_u64_meta(&self, key: &str) -> Result<u64, TransportError> {
        let raw = self.storage.reader().get_local_meta(key).await?;
        Ok(raw.and_then(|s| s.parse::<u64>().ok()).unwrap_or(0))
    }

    async fn read_i64_meta(&self, key: &str) -> Result<i64, TransportError> {
        let raw = self.storage.reader().get_local_meta(key).await?;
        Ok(raw.and_then(|s| s.parse::<i64>().ok()).unwrap_or(0))
    }

    fn emit_event(&self, event: SdkEvent) {
        if let Some(ref tx) = self.event_tx
            && tx.try_send(event).is_err()
        {
            warn!(
                target: "core_sdk::sync::watermark_sync",
                "dropping SdkEvent because UI event channel is full or closed"
            );
        }
    }
}

fn map_proto_msg_type(raw: i32) -> &'static str {
    match proto::MessageType::try_from(raw).unwrap_or(proto::MessageType::Text) {
        proto::MessageType::Media => "MEDIA",
        proto::MessageType::CallEvent => "CALL_EVENT",
        proto::MessageType::SystemGroup => "SYSTEM_GROUP",
        proto::MessageType::Unspecified | proto::MessageType::Text => "TEXT",
    }
}

fn map_proto_member_role(raw: i32) -> &'static str {
    match proto::MemberRole::try_from(raw).unwrap_or(proto::MemberRole::Member) {
        proto::MemberRole::Owner => "OWNER",
        proto::MemberRole::Admin => "ADMIN",
        proto::MemberRole::Unspecified | proto::MemberRole::Member => "MEMBER",
    }
}

fn build_message_metadata_json(item: &proto::MessageItem) -> String {
    let mut map = serde_json::Map::new();
    if let Some(ref media) = item.media {
        map.insert(
            "media".to_owned(),
            serde_json::json!({
                "media_id": media.media_id,
                "file_name": media.file_name,
                "mime_type": media.mime_type,
                "size_bytes": media.size_bytes,
                "width": media.width,
                "height": media.height,
                "has_thumbnail": media.has_thumbnail,
            }),
        );
    }
    if let Some(ref sys) = item.system_event {
        map.insert(
            "system_event".to_owned(),
            serde_json::json!({
                "event_kind": sys.event_kind,
                "actor_user_id": sys.actor_user_id,
                "target_user_id": sys.target_user_id,
                "new_role": map_proto_member_role(sys.new_role),
                "new_title": sys.new_title,
            }),
        );
    }
    if map.is_empty() {
        "{}".to_owned()
    } else {
        serde_json::Value::Object(map).to_string()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use chat_proto::v1 as proto;
    use chat_proto::v1::wire_payload;
    use tempfile::tempdir;
    use tokio::sync::mpsc;

    use crate::storage::{
        ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
        NewMessageRecord, PageDirection, SyncStateRow,
    };
    use crate::transport::{
        CoreErrorCode, SdkEvent, TimelineMarkerKind, TransportError, WsTransport,
    };

    use super::{META_LAST_EDIT_CURSOR_MS, META_LAST_TOMBSTONE_ID, WatermarkSyncEngine};

    #[derive(Debug, Default)]
    struct MockSyncTransport {
        sync_response: Mutex<Option<proto::SyncWatermarksResponse>>,
        delta_batches: Mutex<HashMap<(String, u32, u64), proto::DeltaBatch>>,
        captured_sync_requests: Mutex<Vec<proto::SyncWatermarksRequest>>,
        captured_delta_requests: Mutex<Vec<proto::FetchDeltaRangeRequest>>,
    }

    impl MockSyncTransport {
        fn set_sync_response(&self, resp: proto::SyncWatermarksResponse) {
            *self.sync_response.lock().expect("lock") = Some(resp);
        }

        fn add_delta_batch(
            &self,
            conv_id: &str,
            epoch: u32,
            from_seq: u64,
            batch: proto::DeltaBatch,
        ) {
            self.delta_batches
                .lock()
                .expect("lock")
                .insert((conv_id.to_owned(), epoch, from_seq), batch);
        }
    }

    #[async_trait]
    impl WsTransport for MockSyncTransport {
        async fn send_request(
            &self,
            payload: proto::WirePayload,
        ) -> Result<proto::WirePayload, TransportError> {
            match payload.body {
                Some(wire_payload::Body::SyncWatermarksRequest(req)) => {
                    self.captured_sync_requests.lock().expect("lock").push(req);
                    let resp = self
                        .sync_response
                        .lock()
                        .expect("lock")
                        .clone()
                        .expect("mock sync response configured");
                    Ok(proto::WirePayload {
                        body: Some(wire_payload::Body::SyncWatermarksResponse(resp)),
                    })
                }
                Some(wire_payload::Body::FetchDeltaRangeRequest(req)) => {
                    let key = (
                        req.conversation_id.clone(),
                        req.timeline_epoch,
                        req.from_seq_inclusive,
                    );
                    self.captured_delta_requests.lock().expect("lock").push(req);
                    let batch = self
                        .delta_batches
                        .lock()
                        .expect("lock")
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| proto::DeltaBatch {
                            conversation_id: key.0,
                            timeline_epoch: key.1,
                            messages: Vec::new(),
                            next_from_seq: key.2,
                            has_more: false,
                        });
                    Ok(proto::WirePayload {
                        body: Some(wire_payload::Body::DeltaBatch(batch)),
                    })
                }
                _ => Err(TransportError::new(CoreErrorCode::Internal, "unexpected")),
            }
        }

        async fn send_fire_and_forget(
            &self,
            _payload: proto::WirePayload,
        ) -> Result<(), TransportError> {
            Ok(())
        }
    }

    fn setup_storage() -> (tempfile::TempDir, LocalStorage) {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("sync_test.db");
        let factory =
            DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
        let storage = factory.open_storage().expect("open storage");
        (dir, storage)
    }

    fn seed_text_record(
        conv_id: &str,
        srv_id: &str,
        cli_id: &str,
        epoch: i64,
        seq: i64,
        body: &str,
        created_at_ms: i64,
    ) -> NewMessageRecord {
        NewMessageRecord {
            server_msg_id: Some(srv_id.to_owned()),
            client_msg_id: cli_id.to_owned(),
            conversation_id: conv_id.to_owned(),
            timeline_epoch: epoch,
            seq_id: Some(seq),
            seq_sub_order: 0,
            sender_id: "u1".to_owned(),
            msg_type: "TEXT".to_owned(),
            body_text: Some(body.to_owned()),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms,
        }
    }

    async fn seed_conv(storage: &LocalStorage, id: &str, epoch: i64, local_seq: i64) {
        storage
            .writer()
            .upsert_conversation(ConversationRow {
                id: id.to_owned(),
                conv_type: "GROUP".to_owned(),
                title: Some(format!("Room {id}")),
                avatar_media_id: None,
                my_role: "MEMBER".to_owned(),
                current_epoch: epoch,
                server_head_seq: local_seq,
                last_read_seq_id: 0,
                unread_count: 0,
                muted_until_ms: None,
                last_message_preview: None,
                last_message_at_ms: Some(1_000),
                updated_at_ms: 1_000,
            })
            .await
            .expect("upsert conv");
        storage
            .writer()
            .upsert_sync_state(SyncStateRow {
                conversation_id: id.to_owned(),
                timeline_epoch: epoch,
                local_last_seq: local_seq,
                gap_fill_from_seq: None,
                gap_fill_to_seq: None,
                sync_status: "IDLE".to_owned(),
                last_synced_at_ms: 1_000,
            })
            .await
            .expect("upsert sync state");
    }

    fn make_proto_msg(conv_id: &str, epoch: u32, seq: u64, body: &str) -> proto::MessageItem {
        proto::MessageItem {
            server_msg_id: format!("srv-{conv_id}-e{epoch}-s{seq}"),
            client_msg_id: format!("cli-{conv_id}-e{epoch}-s{seq}"),
            conversation_id: conv_id.to_owned(),
            timeline_epoch: epoch,
            seq_id: seq,
            sender_id: "u1".to_owned(),
            msg_type: proto::MessageType::Text as i32,
            body_text: body.to_owned(),
            media: None,
            reply_to_msg_id: String::new(),
            created_at_ms: 10_000 + i64::try_from(seq).expect("seq fits"),
            edited_at_ms: 0,
            revoked_at_ms: 0,
            e2ee_ciphertext: Vec::new(),
            system_event: None,
        }
    }

    fn build_edit_tombstone_remove_response() -> proto::SyncWatermarksResponse {
        let mut sys_msg = make_proto_msg("room-keep", 1, 3, "");
        sys_msg.msg_type = proto::MessageType::SystemGroup as i32;
        sys_msg.system_event = Some(proto::ConversationEvent {
            conversation_id: "room-keep".to_owned(),
            event_kind: "MEMBER_ADDED".to_owned(),
            actor_user_id: "u1".to_owned(),
            target_user_id: "u-new".to_owned(),
            new_role: proto::MemberRole::Admin as i32,
            new_title: String::new(),
            timeline_epoch: 1,
            seq_id: 3,
        });
        proto::SyncWatermarksResponse {
            statuses: vec![proto::RoomSyncStatus {
                conversation_id: "room-keep".to_owned(),
                directive: proto::SyncDirective::DeltaAvailable as i32,
                server_epoch: 1,
                server_head_seq: 3,
                min_retained_seq: 1,
                last_read_seq_id: 2,
                unread_count: 1,
                inline_messages: vec![sys_msg],
                has_more_delta: false,
            }],
            tombstones: vec![proto::RevocationTombstone {
                conversation_id: "room-keep".to_owned(),
                server_msg_id: "srv-revoke".to_owned(),
                timeline_epoch: 1,
                seq_id: 2,
                revoked_by: "u1".to_owned(),
                revoked_at_ms: 5_000,
                tombstone_id: 42,
            }],
            server_tombstone_id: 42,
            discovered_conversation_ids: vec![],
            removed_conversation_ids: vec!["room-kicked".to_owned()],
            edited_messages: vec![proto::MessageItem {
                server_msg_id: "srv-edit".to_owned(),
                client_msg_id: "cli-edit".to_owned(),
                conversation_id: "room-keep".to_owned(),
                timeline_epoch: 1,
                seq_id: 1,
                sender_id: "u1".to_owned(),
                msg_type: proto::MessageType::Text as i32,
                body_text: "đồng bộ phiên bản mới".to_owned(),
                created_at_ms: 1_100,
                edited_at_ms: 4_500,
                ..proto::MessageItem::default()
            }],
            server_edit_cursor_ms: 4_500,
        }
    }

    #[tokio::test]
    async fn sync_handles_edited_messages_tombstones_removed_rooms_and_system_events() {
        // Arrange
        let (_dir, storage) = setup_storage();
        seed_conv(&storage, "room-keep", 1, 2).await;
        seed_conv(&storage, "room-kicked", 1, 5).await;
        let _ = storage
            .writer()
            .upsert_messages_batch(vec![
                seed_text_record(
                    "room-keep",
                    "srv-edit",
                    "cli-edit",
                    1,
                    1,
                    "đồng hồ cũ kỹ",
                    1_100,
                ),
                seed_text_record(
                    "room-keep",
                    "srv-revoke",
                    "cli-revoke",
                    1,
                    2,
                    "bí mật cần thu hồi",
                    1_200,
                ),
            ])
            .await
            .expect("seed msgs");

        let (ev_tx, mut ev_rx) = mpsc::channel(64);
        let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx));
        let transport = Arc::new(MockSyncTransport::default());
        transport.set_sync_response(build_edit_tombstone_remove_response());

        // Act
        let summary = engine
            .sync_all(transport.as_ref(), 6_000)
            .await
            .expect("sync_all");
        let mut events = Vec::new();
        while let Ok(ev) = ev_rx.try_recv() {
            events.push(ev);
        }

        // Assert
        assert_eq!(summary.conversations_removed, 1);
        assert_eq!(summary.tombstones_applied, 1);
        assert_eq!(summary.edited_applied, 1);
        assert!(events.iter().any(|e| matches!(
            e,
            SdkEvent::ConversationRemoved { conversation_id } if conversation_id == "room-kicked"
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            SdkEvent::ConversationMembersChanged { conversation_id } if conversation_id == "room-keep"
        )));

        let convs = storage
            .reader()
            .list_conversations(20, None)
            .await
            .expect("list convs");
        assert_eq!(convs.len(), 1);
        assert_eq!(convs[0].id, "room-keep");

        // Assert: FTS5, local_meta cursors, and conversation_members_cache updated
        let fts = |q: &'static str| {
            let reader = storage.reader().clone();
            async move {
                reader
                    .search_messages_fts(q, Some("room-keep".to_owned()), 10, 0)
                    .await
            }
        };
        assert!(fts("dong ho").await.expect("fts old").is_empty());
        assert_eq!(fts("dong bo").await.expect("fts new").len(), 1);
        assert!(fts("bi mat").await.expect("fts rev").is_empty());
        assert_eq!(
            storage
                .reader()
                .get_local_meta(META_LAST_TOMBSTONE_ID)
                .await
                .expect("meta")
                .as_deref(),
            Some("42")
        );
        assert_eq!(
            storage
                .reader()
                .get_local_meta(META_LAST_EDIT_CURSOR_MS)
                .await
                .expect("meta")
                .as_deref(),
            Some("4500")
        );
        let members = storage
            .reader()
            .get_conversation_members("room-keep")
            .await
            .expect("members");
        assert_eq!(members.len(), 1);
        assert_eq!(
            (members[0].user_id.as_str(), members[0].role.as_str()),
            ("u-new", "ADMIN")
        );
    }

    #[tokio::test]
    async fn sync_gap_expired_inserts_idempotent_marker_and_preserves_old_history() {
        // Arrange
        let (_dir, storage) = setup_storage();
        seed_conv(&storage, "room-gap", 1, 10).await;
        let _ = storage
            .writer()
            .insert_message(seed_text_record(
                "room-gap",
                "srv-old-10",
                "cli-old-10",
                1,
                10,
                "old history seq 10",
                1_000,
            ))
            .await
            .expect("seed old");

        let (ev_tx, mut ev_rx) = mpsc::channel(32);
        let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx));
        let transport = Arc::new(MockSyncTransport::default());
        transport.set_sync_response(proto::SyncWatermarksResponse {
            statuses: vec![proto::RoomSyncStatus {
                conversation_id: "room-gap".to_owned(),
                directive: proto::SyncDirective::SyncGapExpired as i32,
                server_epoch: 1,
                server_head_seq: 52,
                min_retained_seq: 50,
                last_read_seq_id: 10,
                unread_count: 3,
                inline_messages: vec![],
                has_more_delta: true,
            }],
            ..proto::SyncWatermarksResponse::default()
        });
        transport.add_delta_batch(
            "room-gap",
            1,
            50,
            proto::DeltaBatch {
                conversation_id: "room-gap".to_owned(),
                timeline_epoch: 1,
                messages: vec![
                    make_proto_msg("room-gap", 1, 50, "ttl window 50"),
                    make_proto_msg("room-gap", 1, 51, "ttl window 51"),
                    make_proto_msg("room-gap", 1, 52, "ttl window 52"),
                ],
                next_from_seq: 53,
                has_more: false,
            },
        );

        // Act: run sync twice to confirm marker idempotency
        let first = engine
            .sync_all(transport.as_ref(), 7_000)
            .await
            .expect("first sync");
        let second = engine
            .sync_all(transport.as_ref(), 7_500)
            .await
            .expect("second sync");
        let timeline = storage
            .reader()
            .get_messages_page("room-gap", None, PageDirection::Older, 20)
            .await
            .expect("timeline");
        let sync_state = storage
            .reader()
            .get_sync_state("room-gap")
            .await
            .expect("state")
            .expect("present");
        let mut marker_events = 0_usize;
        while let Ok(ev) = ev_rx.try_recv() {
            if matches!(
                ev,
                SdkEvent::TimelineMarkerInserted {
                    kind: TimelineMarkerKind::SyncGapExpired,
                    ..
                }
            ) {
                marker_events += 1;
            }
        }

        // Assert
        assert_eq!(first.gap_markers_inserted, 1);
        assert_eq!(second.gap_markers_inserted, 0, "marker must be idempotent");
        assert_eq!(marker_events, 1);
        assert_eq!(sync_state.local_last_seq, 52);
        assert_eq!(timeline.len(), 5);
        assert_eq!(timeline[3].msg_type, "SYSTEM_SYNC_GAP");
        assert_eq!(timeline[3].seq_id, Some(49));
        assert_eq!(timeline[3].seq_sub_order, 1);
        assert_eq!(timeline[4].seq_id, Some(10));
    }

    #[tokio::test]
    async fn timeline_epoch_reset_inserts_marker_at_epoch_seq_0_and_pulls_new_epoch_messages() {
        // Arrange (gate-2-critique.md §5 #3)
        let (_dir, storage) = setup_storage();
        seed_conv(&storage, "room-epoch", 1, 20).await;
        let _ = storage
            .writer()
            .insert_message(seed_text_record(
                "room-epoch",
                "srv-e1-20",
                "cli-e1-20",
                1,
                20,
                "old epoch message",
                1_000,
            ))
            .await
            .expect("seed e1");

        let engine = WatermarkSyncEngine::new(storage.clone(), None);
        let transport = Arc::new(MockSyncTransport::default());
        transport.set_sync_response(proto::SyncWatermarksResponse {
            statuses: vec![proto::RoomSyncStatus {
                conversation_id: "room-epoch".to_owned(),
                directive: proto::SyncDirective::TimelineEpochReset as i32,
                server_epoch: 2,
                server_head_seq: 12,
                min_retained_seq: 11,
                last_read_seq_id: 0,
                unread_count: 2,
                inline_messages: vec![],
                has_more_delta: true,
            }],
            ..proto::SyncWatermarksResponse::default()
        });
        transport.add_delta_batch(
            "room-epoch",
            2,
            11,
            proto::DeltaBatch {
                conversation_id: "room-epoch".to_owned(),
                timeline_epoch: 2,
                messages: vec![
                    make_proto_msg("room-epoch", 2, 11, "new epoch msg 11"),
                    make_proto_msg("room-epoch", 2, 12, "new epoch msg 12"),
                ],
                next_from_seq: 13,
                has_more: false,
            },
        );

        // Act
        let summary = engine
            .sync_all(transport.as_ref(), 9_000)
            .await
            .expect("epoch reset sync");
        let timeline = storage
            .reader()
            .get_messages_page("room-epoch", None, PageDirection::Older, 20)
            .await
            .expect("timeline");
        let state = storage
            .reader()
            .get_sync_state("room-epoch")
            .await
            .expect("state")
            .expect("present");
        let delta_reqs = transport.captured_delta_requests.lock().expect("lock");

        // Assert
        assert_eq!(summary.epoch_resets_applied, 1);
        assert_eq!(state.timeline_epoch, 2);
        assert_eq!(state.local_last_seq, 12);
        assert_eq!(delta_reqs.len(), 1);
        assert_eq!(delta_reqs[0].timeline_epoch, 2);
        assert_eq!(delta_reqs[0].from_seq_inclusive, 11);
        assert_eq!(delta_reqs[0].to_seq_inclusive, 12);

        // Timeline DESC: (e2, seq 12), (e2, seq 11), (e2, seq 0, sub 1 SYSTEM_EPOCH_RESET), (e1, seq 20)
        assert_eq!(timeline.len(), 4);
        assert_eq!(
            (timeline[0].timeline_epoch, timeline[0].seq_id),
            (2, Some(12))
        );
        assert_eq!(
            (timeline[1].timeline_epoch, timeline[1].seq_id),
            (2, Some(11))
        );
        assert_eq!(timeline[2].msg_type, "SYSTEM_EPOCH_RESET");
        assert_eq!(
            (
                timeline[2].timeline_epoch,
                timeline[2].seq_id,
                timeline[2].seq_sub_order
            ),
            (2, Some(0), 1)
        );
        assert_eq!(
            (timeline[3].timeline_epoch, timeline[3].seq_id),
            (1, Some(20))
        );
    }
}

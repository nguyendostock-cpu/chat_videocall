//! Batched Watermark Sync Engine: single `zstd`-compressed `SyncWatermarksRequest` for up to 500
//! rooms, gap-fill, idempotent `SYSTEM_SYNC_GAP` & `SYSTEM_EPOCH_RESET` markers (`HRK-G2-02` &
//! `gate-2-critique.md` §5 #3), `removed_conversation_ids`, `edited_messages`, `tombstones`,
//! `MessageItem.system_event`, and `SQLite` partition-key lookup for Edit/Revoke (`BLK-G2-03`).

mod apply;
mod delta;
mod domain;
mod live_events;
mod repo;

use std::fmt;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use tokio::sync::mpsc;
use tracing::warn;

use crate::storage::LocalStorage;
use crate::transport::{CoreErrorCode, SdkEvent, TransportError, WsTransport};

pub use domain::{
    DEFAULT_FETCH_DELTA_LIMIT, DEFAULT_INLINE_DELTA_THRESHOLD, MAX_ROOMS_PER_WATERMARK_FRAME,
    META_LAST_EDIT_CURSOR_MS, META_LAST_TOMBSTONE_ID, SyncSummary,
};

/// Client-side Batched Watermark Sync Engine (`US-011`, `US-013`, `US-014`).
#[derive(Clone)]
pub struct WatermarkSyncEngine {
    pub(super) storage: LocalStorage,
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

    pub(super) fn emit_event(&self, event: SdkEvent) {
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

#[cfg(test)]
mod tests;

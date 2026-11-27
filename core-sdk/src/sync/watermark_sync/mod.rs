//! Batched Watermark Sync Engine: single `zstd`-compressed `SyncWatermarksRequest` for up to 500
//! rooms, gap-fill, idempotent `SYSTEM_SYNC_GAP` & `SYSTEM_EPOCH_RESET` markers (`HRK-G2-02` &
//! `gate-2-critique.md` §5 #3), `removed_conversation_ids`, `edited_messages`, `tombstones`,
//! `MessageItem.system_event`, and `SQLite` partition-key lookup for Edit/Revoke (`BLK-G2-03`).

mod apply;
mod delta;
mod domain;
mod edit_decrypt;
mod header;
mod inbound_e2ee;
mod live_events;
mod repo;

use std::fmt;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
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

/// Result of decrypting an incoming E2EE `MessageItem` (`BLK-G3-P4-01`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboundDecryptResult {
    /// Authenticated UTF-8 plaintext ready for local `SQLite` & `FTS5` indexing.
    Plaintext(String),
    /// Structured decryption failure (`DecryptionDesync`): store `body_text = None` + `e2ee_desync` flag.
    Desync { reason: String },
}

/// Optional inbound E2EE decryption hook wired by `CoreRuntime` (defaults to no-op in unit tests).
#[async_trait]
pub trait InboundE2eeDecryptor: Send + Sync + fmt::Debug {
    /// Returns `true` when `conversation_id` has E2EE enabled locally (`SEC-W53-H01`).
    async fn is_conversation_e2ee_enabled(&self, _conversation_id: &str) -> bool {
        false
    }

    async fn decrypt_incoming(&self, item: &proto::MessageItem) -> InboundDecryptResult;

    /// Records a desynced message ID in runtime state (e.g., plaintext rejected in E2EE room).
    fn mark_desync(&self, _conversation_id: &str, _msg_id: &str) {}
}

/// Client-side Batched Watermark Sync Engine (`US-011`, `US-013`, `US-014`).
#[derive(Clone)]
pub struct WatermarkSyncEngine {
    pub(super) storage: LocalStorage,
    event_tx: Option<mpsc::Sender<SdkEvent>>,
    pub(super) e2ee_decryptor: Option<Arc<dyn InboundE2eeDecryptor>>,
    current_user_id: Option<Arc<RwLock<Option<String>>>>,
}

impl fmt::Debug for WatermarkSyncEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WatermarkSyncEngine")
            .field("has_event_sink", &self.event_tx.is_some())
            .field("has_e2ee_decryptor", &self.e2ee_decryptor.is_some())
            .field("has_current_user_id", &self.current_user_id.is_some())
            .finish_non_exhaustive()
    }
}

impl WatermarkSyncEngine {
    /// Creates a new watermark sync engine backed by `storage`.
    #[must_use]
    pub const fn new(storage: LocalStorage, event_tx: Option<mpsc::Sender<SdkEvent>>) -> Self {
        Self {
            storage,
            event_tx,
            e2ee_decryptor: None,
            current_user_id: None,
        }
    }

    /// Attaches an inbound E2EE decryption hook for incoming encrypted `MessageItem`s.
    #[must_use]
    pub fn with_e2ee_decryptor(mut self, decryptor: Arc<dyn InboundE2eeDecryptor>) -> Self {
        self.e2ee_decryptor = Some(decryptor);
        self
    }

    /// Attaches a shared handle to the currently authenticated user ID so incoming self-echoes
    /// never increment `unread_count`.
    #[must_use]
    pub fn with_current_user_id(mut self, current_user_id: Arc<RwLock<Option<String>>>) -> Self {
        self.current_user_id = Some(current_user_id);
        self
    }

    pub(super) fn current_user_id_snapshot(&self) -> Option<String> {
        self.current_user_id
            .as_ref()
            .and_then(|lock| lock.read().ok().and_then(|g| g.clone()))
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

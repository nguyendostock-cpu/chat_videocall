//! Per-room FIFO Outbox draining, ACK handling, Offline-First `SEND_MEDIA` worker handoff,
//! and Permanent Error Isolation (`US-016`, Wave 5.2 `M2`).

use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use prost::Message as _;
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tracing::{debug, warn};

use crate::media::MediaTransferService;
use crate::storage::{LocalStorage, OutboxItemRow};
use crate::transport::{BackoffConfig, CoreErrorCode, SdkEvent, TransportError, WsTransport};

use super::domain::{
    DispatchOutcome, OUTBOX_STATUS_FAILED_PERMANENT, OUTBOX_STATUS_PENDING, OutboxDrainReport,
    SEND_STATUS_FAILED_RETRYABLE, SEND_STATUS_SENT, compute_next_retry_at_ms,
    decode_outbox_payload, group_items_per_room_fifo, is_permanent_outbox_error,
    is_send_payload_type, map_permanent_message_status, needs_staged_media_upload,
};
use super::media_upload_worker::PreparedMediaDispatch;

/// Optional outbound E2EE encryption hook wired by `CoreRuntime` (`BLK-G3-P4-01`, Wave 5.3 `M3`).
#[async_trait]
pub trait OutboxE2eeEncryptor: Send + Sync + fmt::Debug {
    /// Returns `true` when `conversation_id` has E2EE enabled.
    async fn is_e2ee_enabled(&self, conversation_id: &str) -> bool {
        let _ = conversation_id;
        false
    }

    async fn encrypt_for_wire(
        &self,
        conversation_id: &str,
        plaintext: &str,
    ) -> Result<Option<Vec<u8>>, TransportError>;
}

/// Per-room FIFO offline Outbox dispatcher backed by [`LocalStorage`].
#[derive(Clone)]
pub struct OutboxDispatcher {
    pub(super) storage: LocalStorage,
    backoff_config: BackoffConfig,
    event_tx: Option<mpsc::Sender<SdkEvent>>,
    pub(super) e2ee_encryptor: Option<Arc<dyn OutboxE2eeEncryptor>>,
    pub(super) media_service: Option<MediaTransferService>,
    current_user_id: Option<Arc<RwLock<Option<String>>>>,
    drain_lock: Arc<AsyncMutex<()>>,
}

impl fmt::Debug for OutboxDispatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutboxDispatcher")
            .field("backoff_config", &self.backoff_config)
            .field("has_event_sink", &self.event_tx.is_some())
            .field("has_e2ee_encryptor", &self.e2ee_encryptor.is_some())
            .field("has_media_service", &self.media_service.is_some())
            .field("has_current_user_id", &self.current_user_id.is_some())
            .finish_non_exhaustive()
    }
}

impl OutboxDispatcher {
    /// Creates a new Outbox dispatcher over `storage`.
    #[must_use]
    pub fn new(
        storage: LocalStorage,
        backoff_config: BackoffConfig,
        event_tx: Option<mpsc::Sender<SdkEvent>>,
    ) -> Self {
        Self {
            storage,
            backoff_config,
            event_tx,
            e2ee_encryptor: None,
            media_service: None,
            current_user_id: None,
            drain_lock: Arc::new(AsyncMutex::new(())),
        }
    }

    /// Attaches an outbound E2EE encryption hook for E2EE-enabled conversations.
    #[must_use]
    pub fn with_e2ee_encryptor(mut self, encryptor: Arc<dyn OutboxE2eeEncryptor>) -> Self {
        self.e2ee_encryptor = Some(encryptor);
        self
    }

    /// Attaches [`MediaTransferService`] for offline-first `SEND_MEDIA` uploads in `drain_ready`.
    #[must_use]
    pub fn with_media_service(mut self, media_service: MediaTransferService) -> Self {
        self.media_service = Some(media_service);
        self
    }

    /// Attaches a shared handle to the authenticated user ID for direction-aware preview refreshes.
    #[must_use]
    pub fn with_current_user_id(mut self, current_user_id: Arc<RwLock<Option<String>>>) -> Self {
        self.current_user_id = Some(current_user_id);
        self
    }

    /// Emits `SdkEvent::ConversationUpserted` (used after synchronous pending media cancellation).
    pub fn notify_conversation_upserted(&self, conversation_id: &str) {
        self.emit_event(SdkEvent::ConversationUpserted {
            conversation_id: conversation_id.to_owned(),
        });
    }

    pub(super) fn current_user_id_snapshot(&self) -> Option<String> {
        self.current_user_id
            .as_ref()
            .and_then(|lock| lock.read().ok().and_then(|g| g.clone()))
    }

    pub(super) async fn is_conversation_e2ee(&self, conversation_id: &str) -> bool {
        match self.e2ee_encryptor.as_ref() {
            Some(enc) => enc.is_e2ee_enabled(conversation_id).await,
            None => false,
        }
    }

    /// Drains ready `PENDING` outbox entries in **per-room FIFO** order while enforcing
    /// **Permanent Error Isolation** (`US-016` AC#4).
    pub async fn drain_ready<T: WsTransport>(
        &self,
        transport: &T,
        now_ms: i64,
        max_items: u32,
    ) -> Result<OutboxDrainReport, TransportError> {
        let _drain_guard = self.drain_lock.lock().await;
        let ready = self
            .storage
            .reader()
            .get_ready_outbox_items(now_ms, max_items)
            .await?;
        let mut report = OutboxDrainReport::default();
        let mut paused_rooms: HashSet<String> = HashSet::new();

        for (conv_id, items) in group_items_per_room_fifo(ready) {
            for item in items {
                if paused_rooms.contains(&conv_id) {
                    break;
                }
                match self.dispatch_single_item(transport, &item, now_ms).await? {
                    DispatchOutcome::Sent => {
                        report.sent_count = report.sent_count.saturating_add(1);
                    }
                    DispatchOutcome::PermanentFailure => {
                        report.permanent_failed_count =
                            report.permanent_failed_count.saturating_add(1);
                    }
                    DispatchOutcome::RetryScheduled => {
                        report.retry_scheduled_count =
                            report.retry_scheduled_count.saturating_add(1);
                        paused_rooms.insert(conv_id.clone());
                    }
                    DispatchOutcome::Cancelled => {}
                }
            }
        }
        report.paused_rooms_count = paused_rooms.len();
        Ok(report)
    }

    pub(super) fn emit_event(&self, event: SdkEvent) {
        if let Some(ref tx) = self.event_tx {
            let _ = tx.try_send(event);
        }
    }

    async fn dispatch_single_item<T: WsTransport>(
        &self,
        transport: &T,
        item: &OutboxItemRow,
        now_ms: i64,
    ) -> Result<DispatchOutcome, TransportError> {
        let mut payload = decode_outbox_payload(item)?;
        if needs_staged_media_upload(item, &payload) {
            match self
                .prepare_staged_media_for_ws(item, payload, now_ms)
                .await
            {
                Ok(PreparedMediaDispatch::Ready(updated)) => payload = *updated,
                Ok(PreparedMediaDispatch::Cancelled) => return Ok(DispatchOutcome::Cancelled),
                Err(err) => return self.handle_dispatch_error(item, &err, now_ms).await,
            }
        }
        match transport.send_request(payload).await {
            Ok(reply) => {
                self.handle_ack_reply(item, reply, now_ms).await?;
                Ok(DispatchOutcome::Sent)
            }
            Err(err) => self.handle_dispatch_error(item, &err, now_ms).await,
        }
    }

    async fn handle_dispatch_error(
        &self,
        item: &OutboxItemRow,
        err: &TransportError,
        now_ms: i64,
    ) -> Result<DispatchOutcome, TransportError> {
        if is_permanent_outbox_error(err.code()) {
            self.handle_permanent_failure(item, err, now_ms).await?;
            Ok(DispatchOutcome::PermanentFailure)
        } else {
            self.handle_retryable_failure(item, err, now_ms).await?;
            Ok(DispatchOutcome::RetryScheduled)
        }
    }

    async fn handle_permanent_failure(
        &self,
        item: &OutboxItemRow,
        err: &TransportError,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        let msg_status = map_permanent_message_status(err.code());
        warn!(
            target: "core_sdk::sync::outbox",
            conversation_id = %item.conversation_id,
            client_msg_id = %item.client_msg_id,
            error_code = err.code().as_str(),
            message_status = msg_status,
            "isolating permanent outbox failure"
        );
        let _ = self
            .storage
            .writer()
            .update_outbox_state(
                &item.client_msg_id,
                OUTBOX_STATUS_FAILED_PERMANENT,
                item.attempt_count.saturating_add(1),
                now_ms,
                Some(err.code().as_str().to_owned()),
            )
            .await?;
        self.sync_failed_message_status(item, msg_status).await?;
        if is_send_payload_type(&item.payload_type) {
            self.refresh_conversation_preview_and_emit(&item.conversation_id)
                .await?;
        }
        Ok(())
    }

    async fn handle_retryable_failure(
        &self,
        item: &OutboxItemRow,
        err: &TransportError,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        let next_attempt = item.attempt_count.saturating_add(1);
        let next_retry = compute_next_retry_at_ms(
            self.backoff_config,
            item.attempt_count,
            err.retry_after_ms(),
            now_ms,
        );
        debug!(
            target: "core_sdk::sync::outbox",
            conversation_id = %item.conversation_id,
            client_msg_id = %item.client_msg_id,
            error_code = err.code().as_str(),
            next_attempt,
            next_retry_at_ms = next_retry,
            "scheduling retryable outbox item with backoff"
        );
        let _ = self
            .storage
            .writer()
            .update_outbox_state(
                &item.client_msg_id,
                OUTBOX_STATUS_PENDING,
                next_attempt,
                next_retry,
                Some(err.code().as_str().to_owned()),
            )
            .await?;
        self.sync_failed_message_status(item, SEND_STATUS_FAILED_RETRYABLE)
            .await
    }

    async fn handle_ack_reply(
        &self,
        item: &OutboxItemRow,
        reply: proto::WirePayload,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        match reply.body {
            Some(wire_payload::Body::SendMessageAck(ack)) => {
                self.apply_send_ack(item, ack, now_ms).await
            }
            Some(wire_payload::Body::EditMessageAck(ack)) => self.apply_edit_ack(item, ack).await,
            Some(wire_payload::Body::RevokeMessageAck(ack)) => {
                self.apply_revoke_ack(item, ack).await
            }
            _ => Err(TransportError::new(
                CoreErrorCode::Internal,
                "unexpected reply payload for outbox item",
            )),
        }
    }

    async fn apply_send_ack(
        &self,
        item: &OutboxItemRow,
        ack: proto::SendMessageAck,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        let epoch = i64::from(ack.timeline_epoch);
        let seq = i64::try_from(ack.seq_id).unwrap_or(i64::MAX);
        let _ = self
            .storage
            .writer()
            .ack_optimistic_message(
                &ack.conversation_id,
                &ack.client_msg_id,
                &ack.server_msg_id,
                epoch,
                seq,
            )
            .await?;
        let _ = self
            .storage
            .writer()
            .delete_outbox_item(&item.client_msg_id)
            .await?;
        self.emit_event(SdkEvent::MessageUpserted {
            conversation_id: ack.conversation_id.clone(),
            client_msg_id: ack.client_msg_id,
            server_msg_id: Some(ack.server_msg_id),
            seq_id: Some(ack.seq_id),
            send_status: SEND_STATUS_SENT.to_owned(),
        });
        self.update_conversation_on_send_ack(&ack.conversation_id, epoch, seq, now_ms)
            .await
    }

    async fn apply_edit_ack(
        &self,
        item: &OutboxItemRow,
        ack: proto::EditMessageAck,
    ) -> Result<(), TransportError> {
        let mut edited = false;
        if let Ok(req) = proto::EditMessageRequest::decode(item.payload_blob.as_slice()) {
            edited = self
                .storage
                .writer()
                .edit_message(
                    &ack.conversation_id,
                    &ack.server_msg_id,
                    Some(req.new_body_text),
                    ack.edited_at_ms,
                    None,
                )
                .await?;
        }
        let _ = self
            .storage
            .writer()
            .delete_outbox_item(&item.client_msg_id)
            .await?;
        if edited {
            self.refresh_conversation_preview_and_emit(&ack.conversation_id)
                .await?;
        }
        Ok(())
    }

    async fn apply_revoke_ack(
        &self,
        item: &OutboxItemRow,
        ack: proto::RevokeMessageAck,
    ) -> Result<(), TransportError> {
        let revoked = self
            .storage
            .writer()
            .revoke_message(&ack.conversation_id, &ack.server_msg_id, ack.revoked_at_ms)
            .await?;
        let _ = self
            .storage
            .writer()
            .delete_outbox_item(&item.client_msg_id)
            .await?;
        self.emit_event(SdkEvent::MessageRevoked {
            conversation_id: ack.conversation_id.clone(),
            server_msg_id: ack.server_msg_id,
        });
        if revoked {
            self.refresh_conversation_preview_and_emit(&ack.conversation_id)
                .await?;
        }
        Ok(())
    }
}

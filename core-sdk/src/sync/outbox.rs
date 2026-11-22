//! Offline Outbox dispatcher with `UUIDv7` `client_msg_id`, Per-room FIFO ordering, and
//! Permanent Error Isolation (`WP-07`, `US-009`, `US-016`, `BLK-G2-03`).

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use prost::Message as _;
use rusqlite::{OptionalExtension as _, params};
use tokio::sync::mpsc;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::storage::{LocalStorage, MessageRow, NewMessageRecord, NewOutboxItem, OutboxItemRow};
use crate::transport::{
    BackoffConfig, CoreErrorCode, ExponentialBackoff, SdkEvent, TransportError, WsTransport,
};

/// Maximum UTF-8 byte length of a single text message body (`api-design.md` §2.2).
pub const MAX_TEXT_MESSAGE_BYTES: usize = 16_384;

/// `messages.send_status` values enforced by `SQLite` `CHECK` constraint (`migrations.rs`).
pub const SEND_STATUS_SENDING: &str = "SENDING";
pub const SEND_STATUS_SENT: &str = "SENT";
pub const SEND_STATUS_FAILED_RETRYABLE: &str = "FAILED_RETRYABLE";
pub const SEND_STATUS_FAILED_NO_PERMISSION: &str = "FAILED_NO_PERMISSION";
pub const SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE: &str = "FAILED_PAYLOAD_TOO_LARGE";

/// `outbox_queue.status` values enforced by `SQLite` `CHECK` constraint (`migrations.rs`).
pub const OUTBOX_STATUS_PENDING: &str = "PENDING";
pub const OUTBOX_STATUS_IN_FLIGHT: &str = "IN_FLIGHT";
pub const OUTBOX_STATUS_FAILED_PERMANENT: &str = "FAILED_PERMANENT";

const PAYLOAD_TYPE_SEND_TEXT: &str = "SEND_TEXT";
const PAYLOAD_TYPE_SEND_MEDIA: &str = "SEND_MEDIA";
const PAYLOAD_TYPE_EDIT_MSG: &str = "EDIT_MSG";
const PAYLOAD_TYPE_REVOKE_MSG: &str = "REVOKE_MSG";

/// Optimistic local message descriptor returned immediately to UI (`0 ms` perceived latency).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueuedMessage {
    pub local_rowid: i64,
    pub outbox_id: i64,
    pub conversation_id: String,
    pub client_msg_id: String,
    pub send_status: String,
    pub created_at_ms: i64,
}

/// Summary metrics returned by a single [`OutboxDispatcher::drain_ready`] pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutboxDrainReport {
    pub sent_count: usize,
    pub permanent_failed_count: usize,
    pub retry_scheduled_count: usize,
    pub paused_rooms_count: usize,
}

/// Per-room FIFO offline Outbox dispatcher backed by [`LocalStorage`].
#[derive(Clone)]
pub struct OutboxDispatcher {
    storage: LocalStorage,
    backoff_config: BackoffConfig,
    event_tx: Option<mpsc::Sender<SdkEvent>>,
}

impl fmt::Debug for OutboxDispatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutboxDispatcher")
            .field("backoff_config", &self.backoff_config)
            .field("has_event_sink", &self.event_tx.is_some())
            .finish_non_exhaustive()
    }
}

impl OutboxDispatcher {
    /// Creates a new Outbox dispatcher over `storage`.
    #[must_use]
    pub const fn new(
        storage: LocalStorage,
        backoff_config: BackoffConfig,
        event_tx: Option<mpsc::Sender<SdkEvent>>,
    ) -> Self {
        Self {
            storage,
            backoff_config,
            event_tx,
        }
    }

    /// Generates a `UUIDv7` `client_msg_id`, persists an optimistic `SENDING` message row plus a
    /// `PENDING` `outbox_queue` entry, and emits `SdkEvent::MessageUpserted`.
    pub async fn enqueue_text_message(
        &self,
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        body_text: impl Into<String>,
        reply_to_msg_id: Option<String>,
        now_ms: i64,
    ) -> Result<EnqueuedMessage, TransportError> {
        let conv_id = conversation_id.into();
        let sender = sender_id.into();
        let body = body_text.into();

        if body.is_empty() {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "message body_text must not be empty",
            ));
        }
        if body.len() > MAX_TEXT_MESSAGE_BYTES {
            return Err(TransportError::new(
                CoreErrorCode::PayloadTooLarge,
                format!(
                    "message body_text ({} bytes) exceeds {} byte limit",
                    body.len(),
                    MAX_TEXT_MESSAGE_BYTES
                ),
            ));
        }

        let client_msg_id = Uuid::now_v7().to_string();
        let current_epoch = self.current_room_epoch(&conv_id).await?;

        let req = proto::SendMessageRequest {
            conversation_id: conv_id.clone(),
            client_msg_id: client_msg_id.clone(),
            msg_type: proto::MessageType::Text as i32,
            body_text: body.clone(),
            media_id: String::new(),
            reply_to_msg_id: reply_to_msg_id.clone().unwrap_or_default(),
            e2ee_ciphertext: Vec::new(),
        };

        let local_rowid = self
            .storage
            .writer()
            .insert_message(NewMessageRecord {
                server_msg_id: None,
                client_msg_id: client_msg_id.clone(),
                conversation_id: conv_id.clone(),
                timeline_epoch: current_epoch,
                seq_id: None,
                seq_sub_order: 0,
                sender_id: sender,
                msg_type: "TEXT".to_owned(),
                body_text: Some(body),
                media_id: None,
                reply_to_msg_id,
                metadata_json: "{}".to_owned(),
                send_status: SEND_STATUS_SENDING.to_owned(),
                edited_at_ms: None,
                revoked_at_ms: None,
                created_at_ms: now_ms,
            })
            .await?;

        let outbox_id = self
            .storage
            .writer()
            .enqueue_outbox(NewOutboxItem {
                client_msg_id: client_msg_id.clone(),
                conversation_id: conv_id.clone(),
                payload_type: PAYLOAD_TYPE_SEND_TEXT.to_owned(),
                payload_blob: req.encode_to_vec(),
                local_file_path: None,
                next_retry_at_ms: now_ms,
                created_at_ms: now_ms,
            })
            .await?;

        self.emit_event(SdkEvent::MessageUpserted {
            conversation_id: conv_id.clone(),
            client_msg_id: client_msg_id.clone(),
            server_msg_id: None,
            seq_id: None,
            send_status: SEND_STATUS_SENDING.to_owned(),
        });

        Ok(EnqueuedMessage {
            local_rowid,
            outbox_id,
            conversation_id: conv_id,
            client_msg_id,
            send_status: SEND_STATUS_SENDING.to_owned(),
            created_at_ms: now_ms,
        })
    }

    /// Enqueues an already-uploaded media message (`media_id` confirmed via `/complete`) with
    /// optional caption and local cached file path (never storing 25 MiB blobs in `SQLite`).
    #[allow(clippy::too_many_arguments)]
    pub async fn enqueue_media_message(
        &self,
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        media_id: impl Into<String>,
        caption: Option<String>,
        local_file_path: Option<String>,
        reply_to_msg_id: Option<String>,
        now_ms: i64,
    ) -> Result<EnqueuedMessage, TransportError> {
        let conv_id = conversation_id.into();
        let sender = sender_id.into();
        let media = media_id.into();

        if media.trim().is_empty() {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "media_id must not be empty",
            ));
        }
        if let Some(ref cap) = caption
            && cap.len() > MAX_TEXT_MESSAGE_BYTES
        {
            return Err(TransportError::new(
                CoreErrorCode::PayloadTooLarge,
                format!("caption exceeds {MAX_TEXT_MESSAGE_BYTES} byte limit"),
            ));
        }

        let client_msg_id = Uuid::now_v7().to_string();
        let current_epoch = self.current_room_epoch(&conv_id).await?;

        let req = proto::SendMessageRequest {
            conversation_id: conv_id.clone(),
            client_msg_id: client_msg_id.clone(),
            msg_type: proto::MessageType::Media as i32,
            body_text: caption.clone().unwrap_or_default(),
            media_id: media.clone(),
            reply_to_msg_id: reply_to_msg_id.clone().unwrap_or_default(),
            e2ee_ciphertext: Vec::new(),
        };

        let local_rowid = self
            .storage
            .writer()
            .insert_message(NewMessageRecord {
                server_msg_id: None,
                client_msg_id: client_msg_id.clone(),
                conversation_id: conv_id.clone(),
                timeline_epoch: current_epoch,
                seq_id: None,
                seq_sub_order: 0,
                sender_id: sender,
                msg_type: "MEDIA".to_owned(),
                body_text: caption,
                media_id: Some(media),
                reply_to_msg_id,
                metadata_json: "{}".to_owned(),
                send_status: SEND_STATUS_SENDING.to_owned(),
                edited_at_ms: None,
                revoked_at_ms: None,
                created_at_ms: now_ms,
            })
            .await?;

        let outbox_id = self
            .storage
            .writer()
            .enqueue_outbox(NewOutboxItem {
                client_msg_id: client_msg_id.clone(),
                conversation_id: conv_id.clone(),
                payload_type: PAYLOAD_TYPE_SEND_MEDIA.to_owned(),
                payload_blob: req.encode_to_vec(),
                local_file_path,
                next_retry_at_ms: now_ms,
                created_at_ms: now_ms,
            })
            .await?;

        self.emit_event(SdkEvent::MessageUpserted {
            conversation_id: conv_id.clone(),
            client_msg_id: client_msg_id.clone(),
            server_msg_id: None,
            seq_id: None,
            send_status: SEND_STATUS_SENDING.to_owned(),
        });

        Ok(EnqueuedMessage {
            local_rowid,
            outbox_id,
            conversation_id: conv_id,
            client_msg_id,
            send_status: SEND_STATUS_SENDING.to_owned(),
            created_at_ms: now_ms,
        })
    }

    /// Enqueues an `EditMessageRequest` populated with `(timeline_epoch, seq_id, created_at_ms)`
    /// read from `SQLite` so the server hits the partitioned primary key directly (`BLK-G2-03`).
    pub async fn enqueue_edit_message(
        &self,
        conversation_id: impl Into<String>,
        server_msg_id: impl Into<String>,
        new_body_text: impl Into<String>,
        now_ms: i64,
    ) -> Result<String, TransportError> {
        let conv_id = conversation_id.into();
        let srv_id = server_msg_id.into();
        let new_body = new_body_text.into();

        if new_body.is_empty() {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "edited message body must not be empty",
            ));
        }
        if new_body.len() > MAX_TEXT_MESSAGE_BYTES {
            return Err(TransportError::new(
                CoreErrorCode::PayloadTooLarge,
                format!("edited body exceeds {MAX_TEXT_MESSAGE_BYTES} byte limit"),
            ));
        }

        let target = self
            .storage
            .reader()
            .get_message_by_server_id(&conv_id, &srv_id)
            .await?
            .ok_or_else(|| {
                TransportError::new(
                    CoreErrorCode::NotFound,
                    "cannot edit message: not found in local SQLite",
                )
            })?;
        let seq_id = target.seq_id.ok_or_else(|| {
            TransportError::new(
                CoreErrorCode::Conflict,
                "cannot edit uncommitted message without seq_id",
            )
        })?;
        let req = proto::EditMessageRequest {
            conversation_id: conv_id.clone(),
            server_msg_id: srv_id,
            original_created_at_ms: target.created_at_ms,
            new_body_text: new_body,
            timeline_epoch: u32::try_from(target.timeline_epoch).unwrap_or(1),
            seq_id: u64::try_from(seq_id).unwrap_or(0),
        };

        let op_id = Uuid::now_v7().to_string();
        let _ = self
            .storage
            .writer()
            .enqueue_outbox(NewOutboxItem {
                client_msg_id: op_id.clone(),
                conversation_id: conv_id,
                payload_type: PAYLOAD_TYPE_EDIT_MSG.to_owned(),
                payload_blob: req.encode_to_vec(),
                local_file_path: None,
                next_retry_at_ms: now_ms,
                created_at_ms: now_ms,
            })
            .await?;

        Ok(op_id)
    }

    /// Enqueues a `RevokeMessageRequest` populated with `(timeline_epoch, seq_id, created_at_ms)`
    /// read from `SQLite` (`BLK-G2-03`).
    pub async fn enqueue_revoke_message(
        &self,
        conversation_id: impl Into<String>,
        server_msg_id: impl Into<String>,
        now_ms: i64,
    ) -> Result<String, TransportError> {
        let conv_id = conversation_id.into();
        let srv_id = server_msg_id.into();

        let target = self
            .storage
            .reader()
            .get_message_by_server_id(&conv_id, &srv_id)
            .await?
            .ok_or_else(|| {
                TransportError::new(
                    CoreErrorCode::NotFound,
                    "cannot revoke message: not found in local SQLite",
                )
            })?;
        let seq_id = target.seq_id.ok_or_else(|| {
            TransportError::new(
                CoreErrorCode::Conflict,
                "cannot revoke uncommitted message without seq_id",
            )
        })?;
        let req = proto::RevokeMessageRequest {
            conversation_id: conv_id.clone(),
            server_msg_id: srv_id,
            original_created_at_ms: target.created_at_ms,
            timeline_epoch: u32::try_from(target.timeline_epoch).unwrap_or(1),
            seq_id: u64::try_from(seq_id).unwrap_or(0),
        };

        let op_id = Uuid::now_v7().to_string();
        let _ = self
            .storage
            .writer()
            .enqueue_outbox(NewOutboxItem {
                client_msg_id: op_id.clone(),
                conversation_id: conv_id,
                payload_type: PAYLOAD_TYPE_REVOKE_MSG.to_owned(),
                payload_blob: req.encode_to_vec(),
                local_file_path: None,
                next_retry_at_ms: now_ms,
                created_at_ms: now_ms,
            })
            .await?;

        Ok(op_id)
    }

    /// Manually resets a previously failed outbox item back to `PENDING` for immediate retry.
    pub async fn retry_outbox_message(
        &self,
        client_msg_id: &str,
        now_ms: i64,
    ) -> Result<bool, TransportError> {
        let updated = self
            .storage
            .writer()
            .update_outbox_state(client_msg_id, OUTBOX_STATUS_PENDING, 0, now_ms, None)
            .await?;
        if updated && let Some(msg) = self.find_message_by_client_id(client_msg_id).await? {
            self.update_message_send_status(&msg, SEND_STATUS_SENDING)
                .await?;
        }
        Ok(updated)
    }

    /// Drains ready `PENDING` outbox entries in **per-room FIFO** order while enforcing
    /// **Permanent Error Isolation** (`US-016` AC#4):
    ///
    /// - Permanent failures (`403 FORBIDDEN`, `413 PAYLOAD_TOO_LARGE`, `400 INVALID_INPUT`) mark
    ///   ONLY that item `FAILED_PERMANENT` and continue dispatching subsequent items in the same
    ///   room and all other rooms.
    /// - Transient failures (`RATE_LIMITED`, `SERVICE_UNAVAILABLE`, `INTERNAL`) schedule backoff
    ///   and pause ONLY that room's FIFO head while other rooms keep delivering normally.
    pub async fn drain_ready<T: WsTransport>(
        &self,
        transport: &T,
        now_ms: i64,
        max_items: u32,
    ) -> Result<OutboxDrainReport, TransportError> {
        let ready_items = self
            .storage
            .reader()
            .get_ready_outbox_items(now_ms, max_items)
            .await?;

        let mut per_room: BTreeMap<String, Vec<OutboxItemRow>> = BTreeMap::new();
        for item in ready_items {
            per_room
                .entry(item.conversation_id.clone())
                .or_default()
                .push(item);
        }
        for items in per_room.values_mut() {
            items.sort_by_key(|row| row.id);
        }

        let mut report = OutboxDrainReport::default();
        let mut paused_rooms: HashSet<String> = HashSet::new();

        for (conv_id, items) in per_room {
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
                }
            }
        }

        report.paused_rooms_count = paused_rooms.len();
        Ok(report)
    }

    async fn dispatch_single_item<T: WsTransport>(
        &self,
        transport: &T,
        item: &OutboxItemRow,
        now_ms: i64,
    ) -> Result<DispatchOutcome, TransportError> {
        let payload = decode_outbox_payload(item)?;
        let send_res = transport.send_request(payload).await;

        match send_res {
            Ok(reply) => {
                self.handle_ack_reply(item, reply).await?;
                Ok(DispatchOutcome::Sent)
            }
            Err(err) if is_permanent_outbox_error(err.code()) => {
                let msg_status = map_permanent_message_status(err.code());
                warn!(
                    target: "core_sdk::sync::outbox",
                    conversation_id = %item.conversation_id,
                    client_msg_id = %item.client_msg_id,
                    error_code = err.code().as_str(),
                    message_status = msg_status,
                    "isolating permanent outbox failure without blocking subsequent messages"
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
                if matches!(
                    item.payload_type.as_str(),
                    PAYLOAD_TYPE_SEND_TEXT | PAYLOAD_TYPE_SEND_MEDIA
                ) && let Some(msg) = self
                    .find_message_by_conv_and_client_id(&item.conversation_id, &item.client_msg_id)
                    .await?
                {
                    self.update_message_send_status(&msg, msg_status).await?;
                    self.emit_event(SdkEvent::MessageUpserted {
                        conversation_id: item.conversation_id.clone(),
                        client_msg_id: item.client_msg_id.clone(),
                        server_msg_id: msg.server_msg_id,
                        seq_id: msg.seq_id.and_then(|s| u64::try_from(s).ok()),
                        send_status: msg_status.to_owned(),
                    });
                }
                Ok(DispatchOutcome::PermanentFailure)
            }
            Err(err) => {
                let next_attempt = item.attempt_count.saturating_add(1);
                let delay_ms = err.retry_after_ms().unwrap_or_else(|| {
                    let mut backoff = ExponentialBackoff::new(self.backoff_config);
                    let attempt_u32 = u32::try_from(item.attempt_count.max(0)).unwrap_or(u32::MAX);
                    let base = backoff.base_delay_for_attempt(attempt_u32);
                    let _ = &mut backoff;
                    u64::try_from(base.as_millis()).unwrap_or(30_000)
                });
                let next_retry_at_ms =
                    now_ms.saturating_add(i64::try_from(delay_ms).unwrap_or(30_000));
                debug!(
                    target: "core_sdk::sync::outbox",
                    conversation_id = %item.conversation_id,
                    client_msg_id = %item.client_msg_id,
                    error_code = err.code().as_str(),
                    next_attempt,
                    next_retry_at_ms,
                    "scheduling retryable outbox item with backoff"
                );
                let _ = self
                    .storage
                    .writer()
                    .update_outbox_state(
                        &item.client_msg_id,
                        OUTBOX_STATUS_PENDING,
                        next_attempt,
                        next_retry_at_ms,
                        Some(err.code().as_str().to_owned()),
                    )
                    .await?;
                if matches!(
                    item.payload_type.as_str(),
                    PAYLOAD_TYPE_SEND_TEXT | PAYLOAD_TYPE_SEND_MEDIA
                ) && let Some(msg) = self
                    .find_message_by_conv_and_client_id(&item.conversation_id, &item.client_msg_id)
                    .await?
                {
                    self.update_message_send_status(&msg, SEND_STATUS_FAILED_RETRYABLE)
                        .await?;
                    self.emit_event(SdkEvent::MessageUpserted {
                        conversation_id: item.conversation_id.clone(),
                        client_msg_id: item.client_msg_id.clone(),
                        server_msg_id: msg.server_msg_id,
                        seq_id: msg.seq_id.and_then(|s| u64::try_from(s).ok()),
                        send_status: SEND_STATUS_FAILED_RETRYABLE.to_owned(),
                    });
                }
                Ok(DispatchOutcome::RetryScheduled)
            }
        }
    }

    async fn handle_ack_reply(
        &self,
        item: &OutboxItemRow,
        reply: proto::WirePayload,
    ) -> Result<(), TransportError> {
        match reply.body {
            Some(wire_payload::Body::SendMessageAck(ack)) => {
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
                    conversation_id: ack.conversation_id,
                    client_msg_id: ack.client_msg_id,
                    server_msg_id: Some(ack.server_msg_id),
                    seq_id: Some(ack.seq_id),
                    send_status: SEND_STATUS_SENT.to_owned(),
                });
                Ok(())
            }
            Some(wire_payload::Body::EditMessageAck(ack)) => {
                if let Ok(req) = proto::EditMessageRequest::decode(item.payload_blob.as_slice()) {
                    let _ = self
                        .storage
                        .writer()
                        .edit_message(
                            &ack.conversation_id,
                            &ack.server_msg_id,
                            req.new_body_text,
                            ack.edited_at_ms,
                        )
                        .await?;
                }
                let _ = self
                    .storage
                    .writer()
                    .delete_outbox_item(&item.client_msg_id)
                    .await?;
                Ok(())
            }
            Some(wire_payload::Body::RevokeMessageAck(ack)) => {
                let _ = self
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
                    conversation_id: ack.conversation_id,
                    server_msg_id: ack.server_msg_id,
                });
                Ok(())
            }
            _ => Err(TransportError::new(
                CoreErrorCode::Internal,
                "unexpected reply payload for outbox item",
            )),
        }
    }

    async fn current_room_epoch(&self, conversation_id: &str) -> Result<i64, TransportError> {
        let sync_state = self
            .storage
            .reader()
            .get_sync_state(conversation_id)
            .await?;
        Ok(sync_state.map_or(1, |s| s.timeline_epoch))
    }

    async fn find_message_by_conv_and_client_id(
        &self,
        conversation_id: &str,
        client_msg_id: &str,
    ) -> Result<Option<MessageRow>, TransportError> {
        let conv = conversation_id.to_owned();
        let cli = client_msg_id.to_owned();
        let row = self
            .storage
            .reader()
            .execute(move |conn| {
                let res = conn
                    .query_row(
                        "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                                timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                                body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                                edited_at_ms, revoked_at_ms, created_at_ms
                         FROM messages
                         WHERE conversation_id = ?1 AND client_msg_id = ?2",
                        params![conv, cli],
                        map_message_row,
                    )
                    .optional()?;
                Ok(res)
            })
            .await?;
        Ok(row)
    }

    async fn find_message_by_client_id(
        &self,
        client_msg_id: &str,
    ) -> Result<Option<MessageRow>, TransportError> {
        let cli = client_msg_id.to_owned();
        let row = self
            .storage
            .reader()
            .execute(move |conn| {
                let res = conn
                    .query_row(
                        "SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
                                timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
                                body_text, media_id, reply_to_msg_id, metadata_json, send_status,
                                edited_at_ms, revoked_at_ms, created_at_ms
                         FROM messages
                         WHERE client_msg_id = ?1",
                        params![cli],
                        map_message_row,
                    )
                    .optional()?;
                Ok(res)
            })
            .await?;
        Ok(row)
    }

    async fn update_message_send_status(
        &self,
        existing: &MessageRow,
        new_status: &str,
    ) -> Result<(), TransportError> {
        let record = NewMessageRecord {
            server_msg_id: existing.server_msg_id.clone(),
            client_msg_id: existing.client_msg_id.clone(),
            conversation_id: existing.conversation_id.clone(),
            timeline_epoch: existing.timeline_epoch,
            seq_id: existing.seq_id,
            seq_sub_order: existing.seq_sub_order,
            sender_id: existing.sender_id.clone(),
            msg_type: existing.msg_type.clone(),
            body_text: existing.body_text.clone(),
            media_id: existing.media_id.clone(),
            reply_to_msg_id: existing.reply_to_msg_id.clone(),
            metadata_json: existing.metadata_json.clone(),
            send_status: new_status.to_owned(),
            edited_at_ms: existing.edited_at_ms,
            revoked_at_ms: existing.revoked_at_ms,
            created_at_ms: existing.created_at_ms,
        };
        let _ = self
            .storage
            .writer()
            .upsert_messages_batch(vec![record])
            .await?;
        Ok(())
    }

    fn emit_event(&self, event: SdkEvent) {
        if let Some(ref tx) = self.event_tx {
            let _ = tx.try_send(event);
        }
    }
}

enum DispatchOutcome {
    Sent,
    PermanentFailure,
    RetryScheduled,
}

const fn is_permanent_outbox_error(code: CoreErrorCode) -> bool {
    matches!(
        code,
        CoreErrorCode::Forbidden
            | CoreErrorCode::PayloadTooLarge
            | CoreErrorCode::InvalidInput
            | CoreErrorCode::NotFound
            | CoreErrorCode::Conflict
    )
}

const fn map_permanent_message_status(code: CoreErrorCode) -> &'static str {
    match code {
        CoreErrorCode::PayloadTooLarge => SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE,
        _ => SEND_STATUS_FAILED_NO_PERMISSION,
    }
}

fn decode_outbox_payload(item: &OutboxItemRow) -> Result<proto::WirePayload, TransportError> {
    let body = match item.payload_type.as_str() {
        PAYLOAD_TYPE_SEND_TEXT | PAYLOAD_TYPE_SEND_MEDIA => {
            let req =
                proto::SendMessageRequest::decode(item.payload_blob.as_slice()).map_err(|err| {
                    TransportError::new(
                        CoreErrorCode::InvalidInput,
                        format!("corrupt SendMessageRequest in outbox: {err}"),
                    )
                })?;
            wire_payload::Body::SendMessageRequest(req)
        }
        PAYLOAD_TYPE_EDIT_MSG => {
            let req =
                proto::EditMessageRequest::decode(item.payload_blob.as_slice()).map_err(|err| {
                    TransportError::new(
                        CoreErrorCode::InvalidInput,
                        format!("corrupt EditMessageRequest in outbox: {err}"),
                    )
                })?;
            wire_payload::Body::EditMessageRequest(req)
        }
        PAYLOAD_TYPE_REVOKE_MSG => {
            let req = proto::RevokeMessageRequest::decode(item.payload_blob.as_slice()).map_err(
                |err| {
                    TransportError::new(
                        CoreErrorCode::InvalidInput,
                        format!("corrupt RevokeMessageRequest in outbox: {err}"),
                    )
                },
            )?;
            wire_payload::Body::RevokeMessageRequest(req)
        }
        other => {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("unsupported outbox payload_type: {other}"),
            ));
        }
    };
    Ok(proto::WirePayload { body: Some(body) })
}

fn map_message_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        local_rowid: row.get(0)?,
        server_msg_id: row.get(1)?,
        client_msg_id: row.get(2)?,
        conversation_id: row.get(3)?,
        timeline_epoch: row.get(4)?,
        seq_id: row.get(5)?,
        seq_sub_order: row.get(6)?,
        sender_id: row.get(7)?,
        msg_type: row.get(8)?,
        body_text: row.get(9)?,
        media_id: row.get(10)?,
        reply_to_msg_id: row.get(11)?,
        metadata_json: row.get(12)?,
        send_status: row.get(13)?,
        edited_at_ms: row.get(14)?,
        revoked_at_ms: row.get(15)?,
        created_at_ms: row.get(16)?,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use chat_proto::v1 as proto;
    use chat_proto::v1::wire_payload;
    use tempfile::tempdir;
    use tokio::sync::mpsc;
    use uuid::Uuid;

    use crate::storage::{
        ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
        NewMessageRecord,
    };
    use crate::transport::{BackoffConfig, CoreErrorCode, TransportError, WsTransport};

    use super::{
        OUTBOX_STATUS_FAILED_PERMANENT, OutboxDispatcher, SEND_STATUS_FAILED_NO_PERMISSION,
        SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE, SEND_STATUS_SENT,
    };

    #[derive(Debug, Default)]
    struct MockOutboxTransport {
        sent_client_ids: Mutex<Vec<String>>,
        edit_requests: Mutex<Vec<proto::EditMessageRequest>>,
        revoke_requests: Mutex<Vec<proto::RevokeMessageRequest>>,
        fail_for_body: Mutex<Vec<(String, CoreErrorCode)>>,
        next_seq: Mutex<u64>,
    }

    impl MockOutboxTransport {
        fn set_failure_for_body(&self, body: &str, code: CoreErrorCode) {
            self.fail_for_body
                .lock()
                .expect("lock")
                .push((body.to_owned(), code));
        }
    }

    #[async_trait]
    impl WsTransport for MockOutboxTransport {
        async fn send_request(
            &self,
            payload: proto::WirePayload,
        ) -> Result<proto::WirePayload, TransportError> {
            match payload.body {
                Some(wire_payload::Body::SendMessageRequest(req)) => {
                    self.sent_client_ids
                        .lock()
                        .expect("lock")
                        .push(req.client_msg_id.clone());
                    let fail = self
                        .fail_for_body
                        .lock()
                        .expect("lock")
                        .iter()
                        .find(|(b, _)| b == &req.body_text)
                        .map(|(_, c)| *c);
                    if let Some(code) = fail {
                        return Err(TransportError::new(code, "simulated failure"));
                    }
                    let seq = {
                        let mut guard = self.next_seq.lock().expect("lock");
                        *guard += 1;
                        *guard
                    };
                    Ok(proto::WirePayload {
                        body: Some(wire_payload::Body::SendMessageAck(proto::SendMessageAck {
                            conversation_id: req.conversation_id,
                            client_msg_id: req.client_msg_id,
                            server_msg_id: format!("srv-{seq}"),
                            timeline_epoch: 1,
                            seq_id: seq,
                            created_at_ms: 5_000,
                            is_duplicate: false,
                        })),
                    })
                }
                Some(wire_payload::Body::EditMessageRequest(req)) => {
                    let conv = req.conversation_id.clone();
                    let msg_id = req.server_msg_id.clone();
                    self.edit_requests.lock().expect("lock").push(req);
                    Ok(proto::WirePayload {
                        body: Some(wire_payload::Body::EditMessageAck(proto::EditMessageAck {
                            conversation_id: conv,
                            server_msg_id: msg_id,
                            edited_at_ms: 9_000,
                        })),
                    })
                }
                Some(wire_payload::Body::RevokeMessageRequest(req)) => {
                    let conv = req.conversation_id.clone();
                    let msg_id = req.server_msg_id.clone();
                    self.revoke_requests.lock().expect("lock").push(req);
                    Ok(proto::WirePayload {
                        body: Some(wire_payload::Body::RevokeMessageAck(
                            proto::RevokeMessageAck {
                                conversation_id: conv,
                                server_msg_id: msg_id,
                                revoked_at_ms: 9_500,
                            },
                        )),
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

    async fn setup_storage() -> (tempfile::TempDir, LocalStorage) {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("outbox_test.db");
        let factory =
            DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
        let storage = factory.open_storage().expect("open storage");
        for cid in ["room-a", "room-b"] {
            storage
                .writer()
                .upsert_conversation(ConversationRow {
                    id: cid.to_owned(),
                    conv_type: "DIRECT".to_owned(),
                    title: Some(cid.to_owned()),
                    avatar_media_id: None,
                    my_role: "MEMBER".to_owned(),
                    current_epoch: 1,
                    server_head_seq: 0,
                    last_read_seq_id: 0,
                    unread_count: 0,
                    muted_until_ms: None,
                    last_message_preview: None,
                    last_message_at_ms: Some(1_000),
                    updated_at_ms: 1_000,
                })
                .await
                .expect("upsert conv");
        }
        (dir, storage)
    }

    #[tokio::test]
    async fn outbox_isolates_403_and_413_permanent_errors_without_blocking_same_or_other_rooms() {
        // Arrange
        let (_dir, storage) = setup_storage().await;
        let (ev_tx, _ev_rx) = mpsc::channel(32);
        let dispatcher =
            OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), Some(ev_tx));
        let transport = Arc::new(MockOutboxTransport::default());
        transport.set_failure_for_body("forbidden-msg", CoreErrorCode::Forbidden);
        transport.set_failure_for_body("oversized-msg", CoreErrorCode::PayloadTooLarge);

        let m1 = dispatcher
            .enqueue_text_message("room-a", "u1", "forbidden-msg", None, 1_000)
            .await
            .expect("enqueue m1");
        let m2 = dispatcher
            .enqueue_text_message("room-a", "u1", "oversized-msg", None, 1_001)
            .await
            .expect("enqueue m2");
        let m3 = dispatcher
            .enqueue_text_message("room-a", "u1", "ok-after-permanent-in-room-a", None, 1_002)
            .await
            .expect("enqueue m3");
        let m4 = dispatcher
            .enqueue_text_message("room-b", "u1", "ok-in-room-b", None, 1_003)
            .await
            .expect("enqueue m4");

        // Verify UUIDv7 version on generated client_msg_id
        let parsed_uuid = Uuid::parse_str(&m1.client_msg_id).expect("valid uuid");
        assert_eq!(parsed_uuid.get_version_num(), 7);

        // Act
        let report = dispatcher
            .drain_ready(transport.as_ref(), 2_000, 20)
            .await
            .expect("drain");

        // Check persisted statuses
        let pending_a = storage
            .reader()
            .get_pending_messages("room-a")
            .await
            .expect("pending a");
        let committed_a = storage
            .reader()
            .get_messages_page("room-a", None, crate::storage::PageDirection::Older, 10)
            .await
            .expect("committed a");
        let committed_b = storage
            .reader()
            .get_messages_page("room-b", None, crate::storage::PageDirection::Older, 10)
            .await
            .expect("committed b");
        let ready_after = storage
            .reader()
            .get_ready_outbox_items(9_999, 20)
            .await
            .expect("ready after");

        // Assert
        assert_eq!(report.permanent_failed_count, 2);
        assert_eq!(report.sent_count, 2);
        assert_eq!(report.paused_rooms_count, 0);
        assert!(
            ready_after.is_empty(),
            "FAILED_PERMANENT items must be skipped by idx_outbox_queue_ready"
        );
        assert_eq!(pending_a.len(), 2);
        assert_eq!(pending_a[0].client_msg_id, m1.client_msg_id);
        assert_eq!(pending_a[0].send_status, SEND_STATUS_FAILED_NO_PERMISSION);
        assert_eq!(pending_a[1].client_msg_id, m2.client_msg_id);
        assert_eq!(
            pending_a[1].send_status,
            SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE
        );
        assert_eq!(committed_a.len(), 1);
        assert_eq!(committed_a[0].client_msg_id, m3.client_msg_id);
        assert_eq!(committed_a[0].send_status, SEND_STATUS_SENT);
        assert_eq!(committed_b.len(), 1);
        assert_eq!(committed_b[0].client_msg_id, m4.client_msg_id);
        assert_eq!(committed_b[0].send_status, SEND_STATUS_SENT);

        // Check outbox row status explicitly
        let status_m1: String = storage
            .reader()
            .execute({
                let cid = m1.client_msg_id.clone();
                move |conn| {
                    let s: String = conn.query_row(
                        "SELECT status FROM outbox_queue WHERE client_msg_id = ?1",
                        rusqlite::params![cid],
                        |r| r.get(0),
                    )?;
                    Ok(s)
                }
            })
            .await
            .expect("query outbox");
        assert_eq!(status_m1, OUTBOX_STATUS_FAILED_PERMANENT);
    }

    #[tokio::test]
    async fn outbox_edit_and_revoke_read_partition_key_fields_from_sqlite() {
        // Arrange
        let (_dir, storage) = setup_storage().await;
        let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None);
        let transport = Arc::new(MockOutboxTransport::default());

        let _ = storage
            .writer()
            .insert_message(NewMessageRecord {
                server_msg_id: Some("srv-42".to_owned()),
                client_msg_id: "cli-42".to_owned(),
                conversation_id: "room-a".to_owned(),
                timeline_epoch: 3,
                seq_id: Some(77),
                seq_sub_order: 0,
                sender_id: "u1".to_owned(),
                msg_type: "TEXT".to_owned(),
                body_text: Some("bản gốc".to_owned()),
                media_id: None,
                reply_to_msg_id: None,
                metadata_json: "{}".to_owned(),
                send_status: SEND_STATUS_SENT.to_owned(),
                edited_at_ms: None,
                revoked_at_ms: None,
                created_at_ms: 1_700_000_123_456,
            })
            .await
            .expect("seed msg");

        // Act
        let _edit_op = dispatcher
            .enqueue_edit_message("room-a", "srv-42", "đã chỉnh sửa", 2_000)
            .await
            .expect("enqueue edit");
        let _revoke_op = dispatcher
            .enqueue_revoke_message("room-a", "srv-42", 2_001)
            .await
            .expect("enqueue revoke");
        let report = dispatcher
            .drain_ready(transport.as_ref(), 3_000, 10)
            .await
            .expect("drain");

        // Assert
        assert_eq!(report.sent_count, 2);
        let edits = transport.edit_requests.lock().expect("lock");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].timeline_epoch, 3);
        assert_eq!(edits[0].seq_id, 77);
        assert_eq!(edits[0].original_created_at_ms, 1_700_000_123_456);
        let revokes = transport.revoke_requests.lock().expect("lock");
        assert_eq!(revokes.len(), 1);
        assert_eq!(revokes[0].timeline_epoch, 3);
        assert_eq!(revokes[0].seq_id, 77);
        assert_eq!(revokes[0].original_created_at_ms, 1_700_000_123_456);
    }
}

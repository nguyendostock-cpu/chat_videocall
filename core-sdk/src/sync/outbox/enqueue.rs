//! Outbox enqueueing & manual retry methods on [`OutboxDispatcher`].

use chat_proto::v1 as proto;
use prost::Message as _;
use uuid::Uuid;

use crate::storage::{NewMessageRecord, NewOutboxItem, PreviewInput, encode_message_preview};
use crate::transport::{CoreErrorCode, SdkEvent, TransportError};

use super::dispatcher::OutboxDispatcher;
use super::domain::{
    EnqueuedMessage, MAX_TEXT_MESSAGE_BYTES, OUTBOX_STATUS_PENDING, OptimisticMessageParams,
    OutboundMediaMeta, PAYLOAD_TYPE_EDIT_MSG, PAYLOAD_TYPE_REVOKE_MSG, PAYLOAD_TYPE_SEND_MEDIA,
    PAYLOAD_TYPE_SEND_TEXT, SEND_STATUS_SENDING, StagedOutboundMedia, build_edit_request,
    build_optimistic_message, build_outbound_media_metadata, build_revoke_request,
    validate_media_enqueue, validate_non_empty_text, validate_staged_media_enqueue,
};
use super::e2ee_media_meta::{build_staged_e2ee_media_metadata, generate_staged_e2ee_media_keys};

struct MediaEnqueueSpec {
    conv_id: String,
    sender: String,
    client_msg_id: String,
    media: OutboundMediaMeta,
    wire_media_id: String,
    caption: Option<String>,
    reply_to_msg_id: Option<String>,
    now_ms: i64,
}

impl OutboxDispatcher {
    /// Enqueues an optimistic `SENDING` text message plus `PENDING` outbox item (`0 ms`).
    pub async fn enqueue_text_message(
        &self,
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        body_text: impl Into<String>,
        reply_to_msg_id: Option<String>,
        now_ms: i64,
    ) -> Result<EnqueuedMessage, TransportError> {
        let (conv_id, sender, body) = (conversation_id.into(), sender_id.into(), body_text.into());
        validate_non_empty_text(&body, "message body_text must not be empty", |len| {
            format!("message body_text ({len} bytes) exceeds {MAX_TEXT_MESSAGE_BYTES} byte limit")
        })?;
        let client_msg_id = Uuid::now_v7().to_string();
        let current_epoch = self.current_room_epoch(&conv_id).await?;
        let (wire_body, wire_ct) = self.prepare_wire_body(&conv_id, &body).await?;
        let metadata_json = if wire_ct.is_empty() {
            "{}".to_owned()
        } else {
            r#"{"e2ee":true}"#.to_owned()
        };
        let req = proto::SendMessageRequest {
            conversation_id: conv_id.clone(),
            client_msg_id: client_msg_id.clone(),
            msg_type: proto::MessageType::Text as i32,
            body_text: wire_body,
            media_id: String::new(),
            reply_to_msg_id: reply_to_msg_id.clone().unwrap_or_default(),
            e2ee_ciphertext: wire_ct,
        };
        let msg = build_optimistic_message(OptimisticMessageParams {
            conv_id: &conv_id,
            client_msg_id: &client_msg_id,
            current_epoch,
            sender_id: sender,
            msg_type: "TEXT",
            body_text: Some(body),
            media_id: None,
            reply_to_msg_id,
            metadata_json,
            now_ms,
        });
        self.persist_optimistic_and_outbox(
            msg,
            PAYLOAD_TYPE_SEND_TEXT,
            req.encode_to_vec(),
            None,
            now_ms,
        )
        .await
    }

    /// Enqueues an already-uploaded media message (`media_id` confirmed via `/complete`).
    pub async fn enqueue_media_message(
        &self,
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        media: OutboundMediaMeta,
        caption: Option<String>,
        reply_to_msg_id: Option<String>,
        now_ms: i64,
    ) -> Result<EnqueuedMessage, TransportError> {
        validate_media_enqueue(&media.media_id, caption.as_deref())?;
        let wire_media_id = media.media_id.clone();
        self.enqueue_media_inner(MediaEnqueueSpec {
            conv_id: conversation_id.into(),
            sender: sender_id.into(),
            client_msg_id: Uuid::now_v7().to_string(),
            media,
            wire_media_id,
            caption,
            reply_to_msg_id,
            now_ms,
        })
        .await
    }

    /// Enqueues a staged offline-first `SEND_MEDIA` message; for E2EE rooms, persists deterministic
    /// `CME1` keys in `messages.metadata_json` so Crash Window `(b)` retries are bit-identical.
    pub async fn enqueue_staged_media_message(
        &self,
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        staged: StagedOutboundMedia,
        caption: Option<String>,
        reply_to_msg_id: Option<String>,
        now_ms: i64,
    ) -> Result<EnqueuedMessage, TransportError> {
        validate_staged_media_enqueue(
            &staged.client_msg_id,
            &staged.staged_file_path,
            caption.as_deref(),
        )?;
        let client_msg_id = staged.client_msg_id;
        let media = OutboundMediaMeta {
            media_id: client_msg_id.clone(),
            file_name: staged.file_name,
            mime_type: staged.mime_type,
            size_bytes: staged.size_bytes,
            width: staged.width,
            height: staged.height,
            has_thumbnail: staged.has_thumbnail,
            local_file_path: Some(staged.staged_file_path),
        };
        self.enqueue_media_inner(MediaEnqueueSpec {
            conv_id: conversation_id.into(),
            sender: sender_id.into(),
            client_msg_id,
            media,
            wire_media_id: String::new(),
            caption,
            reply_to_msg_id,
            now_ms,
        })
        .await
    }

    /// Enqueues an `EditMessageRequest` populated with `(timeline_epoch, seq_id, created_at_ms)`.
    pub async fn enqueue_edit_message(
        &self,
        conversation_id: impl Into<String>,
        server_msg_id: impl Into<String>,
        new_body_text: impl Into<String>,
        now_ms: i64,
    ) -> Result<String, TransportError> {
        let (conv_id, srv_id, body) = (
            conversation_id.into(),
            server_msg_id.into(),
            new_body_text.into(),
        );
        validate_non_empty_text(&body, "edited message body must not be empty", |_| {
            format!("edited body exceeds {MAX_TEXT_MESSAGE_BYTES} byte limit")
        })?;
        let target = self
            .storage
            .reader()
            .get_message_by_server_id(&conv_id, &srv_id)
            .await?
            .ok_or_else(|| TransportError::new(CoreErrorCode::NotFound, "edit target not found"))?;
        let blob = build_edit_request(&target, srv_id, body)?.encode_to_vec();
        self.enqueue_mutation_op(conv_id, PAYLOAD_TYPE_EDIT_MSG, blob, now_ms)
            .await
    }

    /// Enqueues a `RevokeMessageRequest` populated with `(timeline_epoch, seq_id, created_at_ms)`.
    pub async fn enqueue_revoke_message(
        &self,
        conversation_id: impl Into<String>,
        server_msg_id: impl Into<String>,
        now_ms: i64,
    ) -> Result<String, TransportError> {
        let (conv_id, srv_id) = (conversation_id.into(), server_msg_id.into());
        let target = self
            .storage
            .reader()
            .get_message_by_server_id(&conv_id, &srv_id)
            .await?
            .ok_or_else(|| {
                TransportError::new(CoreErrorCode::NotFound, "revoke target not found")
            })?;
        let blob = build_revoke_request(&target, srv_id)?.encode_to_vec();
        self.enqueue_mutation_op(conv_id, PAYLOAD_TYPE_REVOKE_MSG, blob, now_ms)
            .await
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

    async fn enqueue_media_inner(
        &self,
        spec: MediaEnqueueSpec,
    ) -> Result<EnqueuedMessage, TransportError> {
        let current_epoch = self.current_room_epoch(&spec.conv_id).await?;
        let is_staged_e2ee =
            spec.wire_media_id.is_empty() && self.is_conversation_e2ee(&spec.conv_id).await;
        let (wire_body, wire_ct, metadata_json) = if is_staged_e2ee {
            let keys = generate_staged_e2ee_media_keys(spec.media.has_thumbnail)?;
            (
                String::new(),
                Vec::new(),
                build_staged_e2ee_media_metadata(&spec.media, &keys),
            )
        } else {
            let cap = spec.caption.clone().unwrap_or_default();
            let (wb, wc) = self.prepare_wire_body(&spec.conv_id, &cap).await?;
            let meta = build_outbound_media_metadata(&spec.media, !wc.is_empty());
            (wb, wc, meta)
        };
        let (local_path, display_id) = (spec.media.local_file_path, spec.media.media_id);
        let req = proto::SendMessageRequest {
            conversation_id: spec.conv_id.clone(),
            client_msg_id: spec.client_msg_id.clone(),
            msg_type: proto::MessageType::Media as i32,
            body_text: wire_body,
            media_id: spec.wire_media_id,
            reply_to_msg_id: spec.reply_to_msg_id.clone().unwrap_or_default(),
            e2ee_ciphertext: wire_ct,
        };
        let msg = build_optimistic_message(OptimisticMessageParams {
            conv_id: &spec.conv_id,
            client_msg_id: &spec.client_msg_id,
            current_epoch,
            sender_id: spec.sender,
            msg_type: "MEDIA",
            body_text: spec.caption,
            media_id: Some(display_id),
            reply_to_msg_id: spec.reply_to_msg_id,
            metadata_json,
            now_ms: spec.now_ms,
        });
        self.persist_optimistic_and_outbox(
            msg,
            PAYLOAD_TYPE_SEND_MEDIA,
            req.encode_to_vec(),
            local_path,
            spec.now_ms,
        )
        .await
    }

    async fn persist_optimistic_and_outbox(
        &self,
        msg: NewMessageRecord,
        payload_type: &str,
        payload_blob: Vec<u8>,
        local_file_path: Option<String>,
        now_ms: i64,
    ) -> Result<EnqueuedMessage, TransportError> {
        let (conv_id, client_msg_id, timeline_epoch) = (
            msg.conversation_id.clone(),
            msg.client_msg_id.clone(),
            msg.timeline_epoch,
        );
        let current_uid = self.current_user_id_snapshot();
        let preview = encode_message_preview(&PreviewInput {
            msg_type: &msg.msg_type,
            body_text: msg.body_text.as_deref(),
            metadata_json: Some(&msg.metadata_json),
            sender_id: Some(&msg.sender_id),
            current_user_id: current_uid.as_deref(),
            revoked: false,
            ..PreviewInput::default()
        });
        let local_rowid = self.storage.writer().insert_message(msg).await?;
        let outbox_id = self
            .storage
            .writer()
            .enqueue_outbox(NewOutboxItem {
                client_msg_id: client_msg_id.clone(),
                conversation_id: conv_id.clone(),
                payload_type: payload_type.to_owned(),
                payload_blob,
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
        self.update_conversation_on_outbound_send(&conv_id, preview, now_ms)
            .await?;
        Ok(EnqueuedMessage {
            local_rowid,
            outbox_id,
            conversation_id: conv_id,
            client_msg_id,
            timeline_epoch,
            send_status: SEND_STATUS_SENDING.to_owned(),
            created_at_ms: now_ms,
        })
    }

    async fn enqueue_mutation_op(
        &self,
        conversation_id: String,
        payload_type: &str,
        payload_blob: Vec<u8>,
        now_ms: i64,
    ) -> Result<String, TransportError> {
        let op_id = Uuid::now_v7().to_string();
        let _ = self
            .storage
            .writer()
            .enqueue_outbox(NewOutboxItem {
                client_msg_id: op_id.clone(),
                conversation_id,
                payload_type: payload_type.to_owned(),
                payload_blob,
                local_file_path: None,
                next_retry_at_ms: now_ms,
                created_at_ms: now_ms,
            })
            .await?;
        Ok(op_id)
    }

    async fn prepare_wire_body(
        &self,
        conversation_id: &str,
        plaintext: &str,
    ) -> Result<(String, Vec<u8>), TransportError> {
        if let Some(ref enc) = self.e2ee_encryptor
            && let Some(ct) = enc.encrypt_for_wire(conversation_id, plaintext).await?
        {
            return Ok((String::new(), ct));
        }
        Ok((plaintext.to_owned(), Vec::new()))
    }
}

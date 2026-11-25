//! Outbox enqueueing & manual retry methods on [`OutboxDispatcher`].

use chat_proto::v1 as proto;
use prost::Message as _;
use uuid::Uuid;

use crate::storage::{NewMessageRecord, NewOutboxItem};
use crate::transport::{CoreErrorCode, SdkEvent, TransportError};

use super::dispatcher::OutboxDispatcher;
use super::domain::{
    EnqueuedMessage, MAX_TEXT_MESSAGE_BYTES, OUTBOX_STATUS_PENDING, PAYLOAD_TYPE_EDIT_MSG,
    PAYLOAD_TYPE_REVOKE_MSG, PAYLOAD_TYPE_SEND_MEDIA, PAYLOAD_TYPE_SEND_TEXT, SEND_STATUS_SENDING,
    build_edit_request, build_revoke_request, validate_media_enqueue, validate_non_empty_text,
};

impl OutboxDispatcher {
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
        let (conv_id, sender, body) = (conversation_id.into(), sender_id.into(), body_text.into());
        validate_non_empty_text(&body, "message body_text must not be empty", |len| {
            format!("message body_text ({len} bytes) exceeds {MAX_TEXT_MESSAGE_BYTES} byte limit")
        })?;

        let client_msg_id = Uuid::now_v7().to_string();
        let current_epoch = self.current_room_epoch(&conv_id).await?;
        let (wire_body, wire_ciphertext) = self.prepare_wire_body(&conv_id, &body).await?;
        let req = proto::SendMessageRequest {
            conversation_id: conv_id.clone(),
            client_msg_id: client_msg_id.clone(),
            msg_type: proto::MessageType::Text as i32,
            body_text: wire_body,
            media_id: String::new(),
            reply_to_msg_id: reply_to_msg_id.clone().unwrap_or_default(),
            e2ee_ciphertext: wire_ciphertext,
        };
        let msg = optimistic_message(
            &conv_id,
            &client_msg_id,
            current_epoch,
            sender,
            "TEXT",
            Some(body),
            None,
            reply_to_msg_id,
            now_ms,
        );
        self.persist_optimistic_and_outbox(
            msg,
            PAYLOAD_TYPE_SEND_TEXT,
            req.encode_to_vec(),
            None,
            now_ms,
        )
        .await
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
        let (conv_id, sender, media) = (conversation_id.into(), sender_id.into(), media_id.into());
        validate_media_enqueue(&media, caption.as_deref())?;

        let client_msg_id = Uuid::now_v7().to_string();
        let current_epoch = self.current_room_epoch(&conv_id).await?;
        let raw_caption = caption.clone().unwrap_or_default();
        let (wire_body, wire_ciphertext) = self.prepare_wire_body(&conv_id, &raw_caption).await?;
        let req = proto::SendMessageRequest {
            conversation_id: conv_id.clone(),
            client_msg_id: client_msg_id.clone(),
            msg_type: proto::MessageType::Media as i32,
            body_text: wire_body,
            media_id: media.clone(),
            reply_to_msg_id: reply_to_msg_id.clone().unwrap_or_default(),
            e2ee_ciphertext: wire_ciphertext,
        };
        let msg = optimistic_message(
            &conv_id,
            &client_msg_id,
            current_epoch,
            sender,
            "MEDIA",
            caption,
            Some(media),
            reply_to_msg_id,
            now_ms,
        );
        self.persist_optimistic_and_outbox(
            msg,
            PAYLOAD_TYPE_SEND_MEDIA,
            req.encode_to_vec(),
            local_file_path,
            now_ms,
        )
        .await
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
        let (conv_id, srv_id, new_body) = (
            conversation_id.into(),
            server_msg_id.into(),
            new_body_text.into(),
        );
        validate_non_empty_text(&new_body, "edited message body must not be empty", |_| {
            format!("edited body exceeds {MAX_TEXT_MESSAGE_BYTES} byte limit")
        })?;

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
        let req = build_edit_request(&target, srv_id, new_body)?;
        self.enqueue_mutation_op(conv_id, PAYLOAD_TYPE_EDIT_MSG, req.encode_to_vec(), now_ms)
            .await
    }

    /// Enqueues a `RevokeMessageRequest` populated with `(timeline_epoch, seq_id, created_at_ms)`
    /// read from `SQLite` (`BLK-G2-03`).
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
                TransportError::new(
                    CoreErrorCode::NotFound,
                    "cannot revoke message: not found in local SQLite",
                )
            })?;
        let req = build_revoke_request(&target, srv_id)?;
        self.enqueue_mutation_op(
            conv_id,
            PAYLOAD_TYPE_REVOKE_MSG,
            req.encode_to_vec(),
            now_ms,
        )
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

    async fn persist_optimistic_and_outbox(
        &self,
        msg: NewMessageRecord,
        payload_type: &str,
        payload_blob: Vec<u8>,
        local_file_path: Option<String>,
        now_ms: i64,
    ) -> Result<EnqueuedMessage, TransportError> {
        let conv_id = msg.conversation_id.clone();
        let client_msg_id = msg.client_msg_id.clone();
        let preview =
            crate::sync::build_message_preview(&msg.msg_type, msg.body_text.as_deref(), false);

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
        if let Some(ref encryptor) = self.e2ee_encryptor
            && let Some(ciphertext) = encryptor
                .encrypt_for_wire(conversation_id, plaintext)
                .await?
        {
            return Ok((String::new(), ciphertext));
        }
        Ok((plaintext.to_owned(), Vec::new()))
    }
}

#[allow(clippy::too_many_arguments)]
fn optimistic_message(
    conv_id: &str,
    client_msg_id: &str,
    current_epoch: i64,
    sender_id: String,
    msg_type: &str,
    body_text: Option<String>,
    media_id: Option<String>,
    reply_to_msg_id: Option<String>,
    now_ms: i64,
) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: None,
        client_msg_id: client_msg_id.to_owned(),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: current_epoch,
        seq_id: None,
        seq_sub_order: 0,
        sender_id,
        msg_type: msg_type.to_owned(),
        body_text,
        media_id,
        reply_to_msg_id,
        metadata_json: "{}".to_owned(),
        send_status: SEND_STATUS_SENDING.to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms: now_ms,
    }
}

//! WebSocket ACK reply handlers (`SendMessageAck`, `EditMessageAck`, `RevokeMessageAck`) for
//! [`super::OutboxDispatcher`].

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use prost::Message as _;

use crate::storage::OutboxItemRow;
use crate::transport::{CoreErrorCode, SdkEvent, TransportError};

use super::dispatcher::OutboxDispatcher;
use super::domain::SEND_STATUS_SENT;

impl OutboxDispatcher {
    pub(super) async fn handle_ack_reply(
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

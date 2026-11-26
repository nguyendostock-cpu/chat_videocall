//! `SQLite` persistence queries supporting [`OutboxDispatcher`].

use rusqlite::{OptionalExtension as _, params};

use crate::storage::{MessageRow, NewMessageRecord};
use crate::transport::{SdkEvent, TransportError};

use super::dispatcher::OutboxDispatcher;

const SQL_FIND_MSG_BY_CONV_AND_CLIENT_ID: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1 AND client_msg_id = ?2
";

const SQL_FIND_MSG_BY_CLIENT_ID: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE client_msg_id = ?1
";

impl OutboxDispatcher {
    pub(super) async fn current_room_epoch(
        &self,
        conversation_id: &str,
    ) -> Result<i64, TransportError> {
        let sync_state = self
            .storage
            .reader()
            .get_sync_state(conversation_id)
            .await?;
        Ok(sync_state.map_or(1, |s| s.timeline_epoch))
    }

    pub(super) async fn find_message_by_conv_and_client_id(
        &self,
        conversation_id: &str,
        client_msg_id: &str,
    ) -> Result<Option<MessageRow>, TransportError> {
        let (conv, cli) = (conversation_id.to_owned(), client_msg_id.to_owned());
        let row = self
            .storage
            .reader()
            .execute(move |conn| {
                let res = conn
                    .query_row(
                        SQL_FIND_MSG_BY_CONV_AND_CLIENT_ID,
                        params![conv, cli],
                        map_message_row,
                    )
                    .optional()?;
                Ok(res)
            })
            .await?;
        Ok(row)
    }

    pub(super) async fn find_message_by_client_id(
        &self,
        client_msg_id: &str,
    ) -> Result<Option<MessageRow>, TransportError> {
        let cli = client_msg_id.to_owned();
        let row = self
            .storage
            .reader()
            .execute(move |conn| {
                let res = conn
                    .query_row(SQL_FIND_MSG_BY_CLIENT_ID, params![cli], map_message_row)
                    .optional()?;
                Ok(res)
            })
            .await?;
        Ok(row)
    }

    pub(super) async fn update_message_send_status(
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

    pub(super) async fn update_conversation_on_outbound_send(
        &self,
        conversation_id: &str,
        preview: Option<String>,
        msg_ts_ms: i64,
    ) -> Result<(), TransportError> {
        let Some(mut conv) = self
            .storage
            .reader()
            .get_conversation(conversation_id)
            .await?
        else {
            return Ok(());
        };
        if preview.is_some() {
            conv.last_message_preview = preview;
        }
        conv.last_message_at_ms = Some(conv.last_message_at_ms.unwrap_or(0).max(msg_ts_ms));
        conv.updated_at_ms = msg_ts_ms;
        self.storage.writer().upsert_conversation(conv).await?;
        self.emit_event(SdkEvent::ConversationUpserted {
            conversation_id: conversation_id.to_owned(),
        });
        Ok(())
    }

    pub(super) async fn update_conversation_on_send_ack(
        &self,
        conversation_id: &str,
        epoch: i64,
        seq_id: i64,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        let Some(mut conv) = self
            .storage
            .reader()
            .get_conversation(conversation_id)
            .await?
        else {
            return Ok(());
        };
        if epoch > conv.current_epoch {
            conv.current_epoch = epoch;
            conv.server_head_seq = seq_id;
            conv.last_read_seq_id = seq_id;
        } else if epoch == conv.current_epoch {
            conv.server_head_seq = conv.server_head_seq.max(seq_id);
            conv.last_read_seq_id = conv.last_read_seq_id.max(seq_id);
        }
        conv.unread_count = 0;
        conv.updated_at_ms = now_ms;
        self.storage.writer().upsert_conversation(conv).await?;
        self.emit_event(SdkEvent::ConversationUpserted {
            conversation_id: conversation_id.to_owned(),
        });
        Ok(())
    }

    pub(super) async fn refresh_conversation_preview_and_emit(
        &self,
        conversation_id: &str,
    ) -> Result<(), TransportError> {
        if self
            .storage
            .reader()
            .get_conversation(conversation_id)
            .await?
            .is_none()
        {
            return Ok(());
        }
        let current_uid = self.current_user_id_snapshot();
        let _ = self
            .storage
            .writer()
            .refresh_conversation_preview(conversation_id, current_uid)
            .await?;
        self.emit_event(SdkEvent::ConversationUpserted {
            conversation_id: conversation_id.to_owned(),
        });
        Ok(())
    }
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

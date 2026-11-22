//! Lightweight read-only `SQLite` enrichment queries for `SdkEvent -> CoreEvent` translation.

use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::storage::{ConversationRow, LocalStorage, MessageRow};

use super::dto_chat::{ConversationSummaryDto, MessageDto, MessageTypeDto};
use super::mappers::{map_conversation_row, map_message_row};

const SQL_GET_CONVERSATION_BY_ID: &str = r"
SELECT id, conv_type, title, avatar_media_id, my_role, current_epoch,
       server_head_seq, last_read_seq_id, unread_count, muted_until_ms,
       last_message_preview, last_message_at_ms, updated_at_ms
FROM conversations
WHERE id = ?1
";

const SQL_GET_MESSAGE_BY_CLIENT_ID: &str = r"
SELECT local_rowid, server_msg_id, client_msg_id, conversation_id,
       timeline_epoch, seq_id, seq_sub_order, sender_id, msg_type,
       body_text, media_id, reply_to_msg_id, metadata_json, send_status,
       edited_at_ms, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1 AND client_msg_id = ?2
";

pub(super) async fn load_conversation_or_fallback(
    storage: &LocalStorage,
    conversation_id: &str,
) -> ConversationSummaryDto {
    let conv_id = conversation_id.to_owned();
    let row = storage
        .reader()
        .execute(move |conn| {
            let found = conn
                .query_row(SQL_GET_CONVERSATION_BY_ID, params![conv_id], |r| {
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
                })
                .optional()?;
            Ok(found)
        })
        .await
        .ok()
        .flatten();

    row.map_or_else(
        || ConversationSummaryDto {
            id: conversation_id.to_owned(),
            is_group: false,
            title: String::new(),
            unread_count: 0,
            last_message_at_ms: None,
            avatar_media_id: None,
            my_role: None,
            last_message_preview: None,
            current_epoch: 1,
            server_head_seq: 0,
            last_read_seq_id: 0,
        },
        map_conversation_row,
    )
}

pub(super) async fn load_message_or_fallback(
    storage: &LocalStorage,
    conversation_id: &str,
    client_msg_id: &str,
    server_msg_id: Option<String>,
    seq_id: Option<u64>,
    send_status: String,
) -> MessageDto {
    let conv = conversation_id.to_owned();
    let client_id = client_msg_id.to_owned();
    let row = storage
        .reader()
        .execute(move |conn| {
            let found = conn
                .query_row(
                    SQL_GET_MESSAGE_BY_CLIENT_ID,
                    params![conv, client_id],
                    |r| {
                        Ok(MessageRow {
                            local_rowid: r.get(0)?,
                            server_msg_id: r.get(1)?,
                            client_msg_id: r.get(2)?,
                            conversation_id: r.get(3)?,
                            timeline_epoch: r.get(4)?,
                            seq_id: r.get(5)?,
                            seq_sub_order: r.get(6)?,
                            sender_id: r.get(7)?,
                            msg_type: r.get(8)?,
                            body_text: r.get(9)?,
                            media_id: r.get(10)?,
                            reply_to_msg_id: r.get(11)?,
                            metadata_json: r.get(12)?,
                            send_status: r.get(13)?,
                            edited_at_ms: r.get(14)?,
                            revoked_at_ms: r.get(15)?,
                            created_at_ms: r.get(16)?,
                        })
                    },
                )
                .optional()?;
            Ok(found)
        })
        .await
        .ok()
        .flatten();

    row.map_or_else(
        || {
            fallback_message_dto(
                conversation_id,
                client_msg_id,
                server_msg_id,
                seq_id,
                send_status,
            )
        },
        map_message_row,
    )
}

fn fallback_message_dto(
    conversation_id: &str,
    client_msg_id: &str,
    server_msg_id: Option<String>,
    seq_id: Option<u64>,
    send_status: String,
) -> MessageDto {
    MessageDto {
        local_rowid: 0,
        server_msg_id,
        client_msg_id: Some(client_msg_id.to_owned()),
        conversation_id: conversation_id.to_owned(),
        sender_id: String::new(),
        msg_type: MessageTypeDto::Text,
        timeline_epoch: 1,
        seq_id,
        seq_sub_order: 0,
        body_text: None,
        media_id: None,
        media: None,
        reply_to_msg_id: None,
        send_status,
        created_at_ms: Utc::now().timestamp_millis(),
        edited_at_ms: None,
        revoked_at_ms: None,
        system_event: None,
        marker_kind: None,
    }
}

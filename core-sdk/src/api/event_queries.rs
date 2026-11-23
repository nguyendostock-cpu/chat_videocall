//! `SdkEvent -> CoreEvent` translation and lightweight read-only `SQLite` enrichment queries.

use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::storage::{ConversationRow, LocalStorage, MessageRow};
use crate::transport::SdkEvent;

use super::dto::{ConnectionStateDto, CoreEvent};
use super::dto_calls::CallSignalEventDto;
use super::dto_chat::{ConversationSummaryDto, MessageDto, MessageTypeDto};
use super::error::CoreErrorCode;
use super::mappers::{
    map_connection_state, map_conversation_row, map_marker_kind, map_media_transfer_state,
    map_message_row,
};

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

pub(super) async fn translate_sdk_event(
    storage: &LocalStorage,
    event: SdkEvent,
) -> Option<CoreEvent> {
    match event {
        SdkEvent::ConnectionStateChanged { state } => Some(CoreEvent::ConnectionStateChanged {
            state: map_connection_state(state),
        }),
        SdkEvent::ForceLoggedOut {
            code,
            user_hint_key,
        } => Some(CoreEvent::ForceLoggedOut {
            code: CoreErrorCode::from_transport(code),
            user_hint_key,
        }),
        SdkEvent::ConversationUpserted { conversation_id } => {
            let conversation = load_conversation_or_fallback(storage, &conversation_id).await;
            Some(CoreEvent::ConversationUpserted { conversation })
        }
        SdkEvent::ConversationRemoved { conversation_id } => {
            Some(CoreEvent::ConversationRemoved { conversation_id })
        }
        SdkEvent::ConversationMembersChanged { conversation_id } => {
            Some(CoreEvent::ConversationMembersChanged { conversation_id })
        }
        SdkEvent::MessageUpserted {
            conversation_id,
            client_msg_id,
            server_msg_id,
            seq_id,
            send_status,
        } => {
            let dto = load_message_or_fallback(
                storage,
                &conversation_id,
                &client_msg_id,
                server_msg_id,
                seq_id,
                send_status,
            )
            .await;
            Some(CoreEvent::MessageUpserted {
                message: Box::new(dto),
            })
        }
        other => translate_aux_sdk_event(other),
    }
}

fn translate_aux_sdk_event(event: SdkEvent) -> Option<CoreEvent> {
    match event {
        SdkEvent::MessageRevoked {
            conversation_id,
            server_msg_id,
        } => Some(CoreEvent::MessageRevoked {
            conversation_id,
            server_msg_id,
        }),
        SdkEvent::TimelineMarkerInserted {
            conversation_id,
            kind,
        } => Some(CoreEvent::TimelineMarkerInserted {
            conversation_id,
            kind: map_marker_kind(kind),
        }),
        SdkEvent::ReadReceiptUpdated {
            conversation_id,
            user_id,
            last_read_seq_id,
        } => Some(CoreEvent::ReadReceiptUpdated {
            conversation_id,
            user_id,
            last_read_seq_id,
        }),
        SdkEvent::MediaTransferProgress {
            media_id,
            transferred_bytes,
            total_bytes,
            state,
            local_path,
        } => Some(CoreEvent::MediaTransferProgress {
            media_id,
            transferred_bytes,
            total_bytes,
            state: map_media_transfer_state(state),
            local_path,
        }),
        SdkEvent::ServerDraining { .. } => Some(CoreEvent::ConnectionStateChanged {
            state: ConnectionStateDto::Draining,
        }),
        SdkEvent::UserBlockSynced {
            blocked_user_id,
            is_blocked,
            ..
        } => Some(CoreEvent::UserBlockSynced {
            user_id: blocked_user_id,
            is_blocked,
        }),
        SdkEvent::CallSignalPayload { .. } => Some(CoreEvent::CallSignalReceived {
            event: CallSignalEventDto {
                call_id: String::new(),
                event_type: "SIGNAL".to_owned(),
                payload_json: "{}".to_owned(),
            },
        }),
        _ => None,
    }
}

async fn load_conversation_or_fallback(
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

async fn load_message_or_fallback(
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

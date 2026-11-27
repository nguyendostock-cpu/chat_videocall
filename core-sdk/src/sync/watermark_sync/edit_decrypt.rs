//! Offline E2EE edit decryption, E2EE media payload reconciliation, desync metadata tracking,
//! and affected-conversation preview refresh helpers for [`WatermarkSyncEngine`].

use std::collections::HashSet;

use chat_proto::v1 as proto;
use serde_json::{Map, Value};

use crate::storage::MessageRow;
use crate::sync::outbox::SEND_STATUS_SENT;
use crate::sync::outbox::e2ee_media_meta::{
    E2eeMediaCipherPayload, build_bound_e2ee_media_metadata, parse_e2ee_media_cipher_payload,
};
use crate::transport::{SdkEvent, TransportError};

use super::domain::{map_proto_msg_type, should_apply_edit};
use super::inbound_e2ee::SEND_STATUS_E2EE_DESYNC;
use super::{InboundDecryptResult, WatermarkSyncEngine};

/// Outcome of resolving an offline `edited_messages` entry before applying it locally.
pub(super) enum OfflineEditResolution {
    Plaintext(String),
    MediaPayload(Box<E2eeMediaCipherPayload>),
    Desync,
    Skip,
}

/// Resolves the body outcome for an offline `edited_messages` entry, decrypting
/// `edited.e2ee_ciphertext` when present and failing closed on unencrypted edits in E2EE rooms.
pub(super) async fn resolve_offline_edit_body(
    engine: &WatermarkSyncEngine,
    edited: &proto::MessageItem,
) -> OfflineEditResolution {
    if !edited.e2ee_ciphertext.is_empty() {
        if let Some(ref decryptor) = engine.e2ee_decryptor {
            return match decryptor.decrypt_incoming(edited).await {
                InboundDecryptResult::Plaintext(plain) => {
                    if edited.msg_type == proto::MessageType::Media as i32
                        && let Some(payload) = parse_e2ee_media_cipher_payload(&plain)
                    {
                        return OfflineEditResolution::MediaPayload(Box::new(payload));
                    }
                    if plain.is_empty() {
                        OfflineEditResolution::Skip
                    } else {
                        OfflineEditResolution::Plaintext(plain)
                    }
                }
                InboundDecryptResult::Desync { .. } => OfflineEditResolution::Desync,
            };
        }
        return if edited.body_text.is_empty() {
            OfflineEditResolution::Skip
        } else {
            OfflineEditResolution::Plaintext(edited.body_text.clone())
        };
    }
    if let Some(ref decryptor) = engine.e2ee_decryptor
        && matches!(map_proto_msg_type(edited.msg_type), "TEXT" | "MEDIA")
        && decryptor
            .is_conversation_e2ee_enabled(&edited.conversation_id)
            .await
    {
        decryptor.mark_desync(&edited.conversation_id, &edited.server_msg_id);
        return OfflineEditResolution::Desync;
    }
    OfflineEditResolution::Plaintext(edited.body_text.clone())
}

/// Applies a single offline `edited_messages` item. Checks `get_message_by_server_id` and
/// `should_apply_edit` **before** calling `resolve_offline_edit_body` / `decrypt_incoming` so
/// duplicate or stale edits never advance ratchets (`BLK-W53-01`).
pub(super) async fn apply_offline_edit_item(
    engine: &WatermarkSyncEngine,
    edited: &proto::MessageItem,
) -> Result<bool, TransportError> {
    let Some(row) = engine
        .storage
        .reader()
        .get_message_by_server_id(&edited.conversation_id, &edited.server_msg_id)
        .await?
    else {
        return Ok(false);
    };
    if !should_apply_edit(&row, edited.edited_at_ms) {
        return Ok(false);
    }

    let is_e2ee = !edited.e2ee_ciphertext.is_empty();
    match resolve_offline_edit_body(engine, edited).await {
        OfflineEditResolution::Plaintext(text) => {
            apply_edit_to_row(
                engine,
                row,
                &edited.server_msg_id,
                Some(&text),
                edited.edited_at_ms,
                is_e2ee,
            )
            .await
        }
        OfflineEditResolution::MediaPayload(payload) => {
            apply_e2ee_media_edit_to_row(
                engine,
                row,
                &edited.server_msg_id,
                &payload,
                edited.edited_at_ms,
            )
            .await
        }
        OfflineEditResolution::Desync => {
            apply_edit_to_row(
                engine,
                row,
                &edited.server_msg_id,
                None,
                edited.edited_at_ms,
                true,
            )
            .await
        }
        OfflineEditResolution::Skip => Ok(false),
    }
}

/// Applies a validated message edit to `SQLite` by `(conversation_id, server_msg_id)`.
pub(super) async fn apply_edit_to_local(
    engine: &WatermarkSyncEngine,
    conversation_id: &str,
    server_msg_id: &str,
    new_body_text: Option<&str>,
    edited_at_ms: i64,
    is_e2ee: bool,
) -> Result<bool, TransportError> {
    let Some(row) = engine
        .storage
        .reader()
        .get_message_by_server_id(conversation_id, server_msg_id)
        .await?
    else {
        return Ok(false);
    };
    if !should_apply_edit(&row, edited_at_ms) {
        return Ok(false);
    }
    apply_edit_to_row(
        engine,
        row,
        server_msg_id,
        new_body_text,
        edited_at_ms,
        is_e2ee,
    )
    .await
}

async fn apply_edit_to_row(
    engine: &WatermarkSyncEngine,
    row: MessageRow,
    server_msg_id: &str,
    new_body_text: Option<&str>,
    edited_at_ms: i64,
    is_e2ee: bool,
) -> Result<bool, TransportError> {
    let (new_metadata_json, event_status) = if new_body_text.is_some() {
        (
            clear_e2ee_desync_metadata(&row.metadata_json, is_e2ee),
            SEND_STATUS_SENT,
        )
    } else {
        (
            Some(mark_e2ee_desync_metadata(&row.metadata_json)),
            SEND_STATUS_E2EE_DESYNC,
        )
    };
    let changed = engine
        .storage
        .writer()
        .edit_message(
            &row.conversation_id,
            server_msg_id,
            new_body_text.map(ToOwned::to_owned),
            edited_at_ms,
            new_metadata_json,
        )
        .await?;
    if changed {
        engine.emit_event(SdkEvent::MessageUpserted {
            conversation_id: row.conversation_id,
            client_msg_id: row.client_msg_id,
            server_msg_id: Some(server_msg_id.to_owned()),
            seq_id: row.seq_id.and_then(|s| u64::try_from(s).ok()),
            send_status: event_status.to_owned(),
        });
    }
    Ok(changed)
}

async fn apply_e2ee_media_edit_to_row(
    engine: &WatermarkSyncEngine,
    row: MessageRow,
    server_msg_id: &str,
    payload: &E2eeMediaCipherPayload,
    edited_at_ms: i64,
) -> Result<bool, TransportError> {
    let new_body = (!payload.caption.is_empty()).then(|| payload.caption.clone());
    let new_meta =
        build_bound_e2ee_media_metadata(Some(&row.metadata_json), row.media_id.as_deref(), payload);
    let changed = engine
        .storage
        .writer()
        .edit_message(
            &row.conversation_id,
            server_msg_id,
            new_body,
            edited_at_ms,
            Some(new_meta),
        )
        .await?;
    if changed {
        engine.emit_event(SdkEvent::MessageUpserted {
            conversation_id: row.conversation_id,
            client_msg_id: row.client_msg_id,
            server_msg_id: Some(server_msg_id.to_owned()),
            seq_id: row.seq_id.and_then(|s| u64::try_from(s).ok()),
            send_status: SEND_STATUS_SENT.to_owned(),
        });
    }
    Ok(changed)
}

fn clear_e2ee_desync_metadata(existing_json: &str, ensure_e2ee: bool) -> Option<String> {
    let mut map = serde_json::from_str::<Map<String, Value>>(existing_json).unwrap_or_default();
    let removed = map.remove("e2ee_desync").is_some();
    let added_e2ee = if ensure_e2ee && map.get("e2ee").and_then(Value::as_bool) != Some(true) {
        map.insert("e2ee".to_owned(), Value::Bool(true));
        true
    } else {
        false
    };
    (removed || added_e2ee).then(|| Value::Object(map).to_string())
}

fn mark_e2ee_desync_metadata(existing_json: &str) -> String {
    let mut map = serde_json::from_str::<Map<String, Value>>(existing_json).unwrap_or_default();
    map.insert("e2ee".to_owned(), Value::Bool(true));
    map.insert("e2ee_desync".to_owned(), Value::Bool(true));
    Value::Object(map).to_string()
}

/// Recomputes `conversations.last_message_preview` from `messages` for `conversation_id` and
/// emits [`SdkEvent::ConversationUpserted`] if the room exists locally.
pub(super) async fn refresh_conversation_preview_and_emit(
    engine: &WatermarkSyncEngine,
    conversation_id: &str,
) -> Result<(), TransportError> {
    if engine
        .get_conversation_row(conversation_id)
        .await?
        .is_none()
    {
        return Ok(());
    }
    let current_uid = engine.current_user_id_snapshot();
    let _ = engine
        .storage
        .writer()
        .refresh_conversation_preview(conversation_id, current_uid)
        .await?;
    engine.emit_event(SdkEvent::ConversationUpserted {
        conversation_id: conversation_id.to_owned(),
    });
    Ok(())
}

/// Refreshes previews and emits `ConversationUpserted` for every room affected by tombstones or
/// offline edits.
pub(super) async fn refresh_affected_rooms(
    engine: &WatermarkSyncEngine,
    affected_conv_ids: &HashSet<String>,
) -> Result<(), TransportError> {
    for conv_id in affected_conv_ids {
        refresh_conversation_preview_and_emit(engine, conv_id).await?;
    }
    Ok(())
}

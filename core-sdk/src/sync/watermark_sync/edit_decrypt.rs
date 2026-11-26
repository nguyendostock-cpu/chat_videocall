//! Offline E2EE edit decryption & affected-conversation preview refresh helpers for
//! [`WatermarkSyncEngine`] (`BLK-W51-03`, `HRK-W51-02`).

use std::collections::HashSet;

use chat_proto::v1 as proto;

use crate::transport::{SdkEvent, TransportError};

use super::{InboundDecryptResult, WatermarkSyncEngine};

/// Resolves the plaintext body for an offline `edited_messages` entry, decrypting
/// `edited.e2ee_ciphertext` when present so E2EE offline edits never wipe `body_text` to empty.
pub(super) async fn resolve_offline_edit_body(
    engine: &WatermarkSyncEngine,
    edited: &proto::MessageItem,
) -> Option<String> {
    if !edited.e2ee_ciphertext.is_empty() {
        if let Some(ref decryptor) = engine.e2ee_decryptor {
            return match decryptor.decrypt_incoming(edited).await {
                InboundDecryptResult::Plaintext(plain) if !plain.is_empty() => Some(plain),
                InboundDecryptResult::Plaintext(_) | InboundDecryptResult::Desync { .. } => None,
            };
        }
        return (!edited.body_text.is_empty()).then(|| edited.body_text.clone());
    }
    Some(edited.body_text.clone())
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
/// offline edits that is not already covered by `response.statuses`.
pub(super) async fn refresh_affected_rooms_outside_statuses(
    engine: &WatermarkSyncEngine,
    affected_conv_ids: &HashSet<String>,
    status_conv_ids: &HashSet<String>,
) -> Result<(), TransportError> {
    for conv_id in affected_conv_ids {
        if status_conv_ids.contains(conv_id) {
            continue;
        }
        refresh_conversation_preview_and_emit(engine, conv_id).await?;
    }
    Ok(())
}

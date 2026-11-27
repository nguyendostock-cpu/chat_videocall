//! Inbound E2EE decryption helpers for [`super::WatermarkSyncEngine`]: local decrypted row reuse
//! (`BLK-W53-01`), fail-closed plaintext rejection in E2EE rooms (`SEC-W53-H01`), and `Desync`
//! record/event normalization (`BUG-W53-001`).

use chat_proto::v1 as proto;
use serde_json::{Map, Value};

use crate::storage::{MessageRow, NewMessageRecord};
use crate::sync::outbox::e2ee_media_meta::{
    build_bound_e2ee_media_metadata, parse_e2ee_media_cipher_payload,
};
use crate::transport::SdkEvent;

use super::InboundDecryptResult;

pub(super) const SEND_STATUS_E2EE_DESYNC: &str = "E2EE_DESYNC";

/// Returns `true` if `existing` already holds valid decrypted E2EE keys/plaintext for `item` and
/// reuses its `body_text`, `media_id`, and `metadata_json` without advancing E2EE ratchets.
pub(super) fn try_reuse_existing_e2ee(
    record: &mut NewMessageRecord,
    item: &proto::MessageItem,
    existing: &MessageRow,
) -> bool {
    if existing.revoked_at_ms.is_some() || metadata_has_e2ee_desync(&existing.metadata_json) {
        return false;
    }
    let incoming_edited = item.edited_at_ms.max(0);
    let existing_edited = existing.edited_at_ms.unwrap_or(0).max(0);
    if incoming_edited > existing_edited {
        return false;
    }
    let reusable = match record.msg_type.as_str() {
        "MEDIA" => metadata_has_e2ee_media_file_key(&existing.metadata_json),
        "TEXT" => existing.body_text.is_some(),
        _ => false,
    };
    if !reusable {
        return false;
    }

    record.body_text.clone_from(&existing.body_text);
    record.media_id = record
        .media_id
        .clone()
        .or_else(|| existing.media_id.clone());
    record.metadata_json =
        merge_media_id_into_metadata(&existing.metadata_json, record.media_id.as_deref());
    true
}

/// Applies an [`InboundDecryptResult`] onto `record` and its UI `SdkEvent`.
pub(super) fn apply_inbound_e2ee_outcome(
    record: &mut NewMessageRecord,
    event: &mut SdkEvent,
    outcome: InboundDecryptResult,
) {
    match outcome {
        InboundDecryptResult::Plaintext(plain) => {
            if record.msg_type == "MEDIA"
                && let Some(payload) = parse_e2ee_media_cipher_payload(&plain)
            {
                record.body_text = (!payload.caption.is_empty()).then_some(payload.caption.clone());
                record.metadata_json = build_bound_e2ee_media_metadata(
                    Some(&record.metadata_json),
                    record.media_id.as_deref(),
                    &payload,
                );
            } else {
                record.body_text = (!plain.is_empty()).then_some(plain);
            }
        }
        InboundDecryptResult::Desync { .. } => {
            record.body_text = None;
            record.media_id = None;
            let mut map = serde_json::from_str::<Map<String, Value>>(&record.metadata_json)
                .unwrap_or_default();
            map.insert("e2ee".to_owned(), Value::Bool(true));
            map.insert("e2ee_desync".to_owned(), Value::Bool(true));
            record.metadata_json = Value::Object(map).to_string();
            set_event_send_status(event, SEND_STATUS_E2EE_DESYNC);
        }
    }
}

/// Fail-closed rejection when an E2EE room receives an unencrypted `TEXT`/`MEDIA` message
/// (`SEC-W53-H01`): clears plaintext/media, flags `e2ee_desync`, and marks UI event `E2EE_DESYNC`.
pub(super) fn mark_plaintext_rejected_desync(record: &mut NewMessageRecord, event: &mut SdkEvent) {
    record.body_text = None;
    record.media_id = None;
    r#"{"e2ee":true,"e2ee_desync":true}"#.clone_into(&mut record.metadata_json);
    set_event_send_status(event, SEND_STATUS_E2EE_DESYNC);
}

pub(super) async fn lookup_existing_message(
    storage: &crate::storage::LocalStorage,
    conversation_id: &str,
    item: &proto::MessageItem,
) -> Result<Option<MessageRow>, crate::transport::TransportError> {
    if !item.server_msg_id.is_empty()
        && let Some(row) = storage
            .reader()
            .get_message_by_server_id(conversation_id, &item.server_msg_id)
            .await?
    {
        return Ok(Some(row));
    }
    if !item.client_msg_id.is_empty() {
        return Ok(storage
            .reader()
            .get_message_by_client_id(conversation_id, &item.client_msg_id)
            .await?);
    }
    Ok(None)
}

pub(super) fn set_event_send_status(event: &mut SdkEvent, status: &str) {
    if let SdkEvent::MessageUpserted { send_status, .. } = event {
        status.clone_into(send_status);
    }
}

pub(super) fn metadata_has_e2ee_desync(raw_json: &str) -> bool {
    serde_json::from_str::<Value>(raw_json)
        .ok()
        .and_then(|v| v.get("e2ee_desync").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub(super) fn metadata_has_e2ee_media_file_key(raw_json: &str) -> bool {
    serde_json::from_str::<Value>(raw_json)
        .ok()
        .and_then(|v| {
            v.get("e2ee_media")?
                .get("file_key_b64")?
                .as_str()
                .map(|s| !s.trim().is_empty())
        })
        .unwrap_or(false)
}

fn merge_media_id_into_metadata(existing_json: &str, media_id: Option<&str>) -> String {
    let Some(mid) = media_id.filter(|s| !s.trim().is_empty()) else {
        return existing_json.to_owned();
    };
    let Ok(mut map) = serde_json::from_str::<Map<String, Value>>(existing_json) else {
        return existing_json.to_owned();
    };
    let needs_patch = map
        .get("media")
        .and_then(|m| m.get("media_id"))
        .and_then(Value::as_str)
        .is_some_and(|existing_id| existing_id.trim().is_empty());
    if !needs_patch {
        return existing_json.to_owned();
    }
    if let Some(Value::Object(media_obj)) = map.get_mut("media") {
        media_obj.insert("media_id".to_owned(), Value::String(mid.to_owned()));
        return Value::Object(map).to_string();
    }
    existing_json.to_owned()
}

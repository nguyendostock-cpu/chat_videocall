//! Pure Functional Core for the Offline Outbox (0% SQL, 0% network I/O, 0% system clock).

use std::collections::BTreeMap;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use prost::Message as _;

use crate::storage::{MessageRow, OutboxItemRow};
use crate::transport::{BackoffConfig, CoreErrorCode, ExponentialBackoff, TransportError};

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

pub(super) const PAYLOAD_TYPE_SEND_TEXT: &str = "SEND_TEXT";
pub(super) const PAYLOAD_TYPE_SEND_MEDIA: &str = "SEND_MEDIA";
pub(super) const PAYLOAD_TYPE_EDIT_MSG: &str = "EDIT_MSG";
pub(super) const PAYLOAD_TYPE_REVOKE_MSG: &str = "REVOKE_MSG";

/// Optimistic local message descriptor returned immediately to UI (`0 ms` perceived latency).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueuedMessage {
    pub local_rowid: i64,
    pub outbox_id: i64,
    pub conversation_id: String,
    pub client_msg_id: String,
    pub timeline_epoch: i64,
    pub send_status: String,
    pub created_at_ms: i64,
}

/// Summary metrics returned by a single [`super::OutboxDispatcher::drain_ready`] pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutboxDrainReport {
    pub sent_count: usize,
    pub permanent_failed_count: usize,
    pub retry_scheduled_count: usize,
    pub paused_rooms_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DispatchOutcome {
    Sent,
    PermanentFailure,
    RetryScheduled,
}

pub(super) fn validate_non_empty_text(
    body: &str,
    empty_msg: &str,
    too_large_msg: impl FnOnce(usize) -> String,
) -> Result<(), TransportError> {
    if body.is_empty() {
        return Err(TransportError::new(CoreErrorCode::InvalidInput, empty_msg));
    }
    if body.len() > MAX_TEXT_MESSAGE_BYTES {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            too_large_msg(body.len()),
        ));
    }
    Ok(())
}

pub(super) fn validate_media_enqueue(
    media_id: &str,
    caption: Option<&str>,
) -> Result<(), TransportError> {
    if media_id.trim().is_empty() {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "media_id must not be empty",
        ));
    }
    if let Some(cap) = caption
        && cap.len() > MAX_TEXT_MESSAGE_BYTES
    {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!("caption exceeds {MAX_TEXT_MESSAGE_BYTES} byte limit"),
        ));
    }
    Ok(())
}

pub(super) fn group_items_per_room_fifo(
    items: Vec<OutboxItemRow>,
) -> BTreeMap<String, Vec<OutboxItemRow>> {
    let mut per_room: BTreeMap<String, Vec<OutboxItemRow>> = BTreeMap::new();
    for item in items {
        per_room
            .entry(item.conversation_id.clone())
            .or_default()
            .push(item);
    }
    for queue in per_room.values_mut() {
        queue.sort_by_key(|row| row.id);
    }
    per_room
}

pub(super) const fn is_permanent_outbox_error(code: CoreErrorCode) -> bool {
    matches!(
        code,
        CoreErrorCode::Forbidden
            | CoreErrorCode::PayloadTooLarge
            | CoreErrorCode::InvalidInput
            | CoreErrorCode::NotFound
            | CoreErrorCode::Conflict
    )
}

pub(super) const fn map_permanent_message_status(code: CoreErrorCode) -> &'static str {
    match code {
        CoreErrorCode::PayloadTooLarge => SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE,
        _ => SEND_STATUS_FAILED_NO_PERMISSION,
    }
}

pub(super) fn is_send_payload_type(payload_type: &str) -> bool {
    matches!(
        payload_type,
        PAYLOAD_TYPE_SEND_TEXT | PAYLOAD_TYPE_SEND_MEDIA
    )
}

pub(super) fn compute_next_retry_at_ms(
    backoff_config: BackoffConfig,
    attempt_count: i64,
    server_retry_after_ms: Option<u64>,
    now_ms: i64,
) -> i64 {
    let delay_ms = server_retry_after_ms.unwrap_or_else(|| {
        let backoff = ExponentialBackoff::new(backoff_config);
        let attempt_u32 = u32::try_from(attempt_count.max(0)).unwrap_or(u32::MAX);
        let base = backoff.base_delay_for_attempt(attempt_u32);
        u64::try_from(base.as_millis()).unwrap_or(30_000)
    });
    now_ms.saturating_add(i64::try_from(delay_ms).unwrap_or(30_000))
}

pub(super) fn build_edit_request(
    target: &MessageRow,
    server_msg_id: String,
    new_body_text: String,
) -> Result<proto::EditMessageRequest, TransportError> {
    let seq_id = target.seq_id.ok_or_else(|| {
        TransportError::new(
            CoreErrorCode::Conflict,
            "cannot edit uncommitted message without seq_id",
        )
    })?;
    Ok(proto::EditMessageRequest {
        conversation_id: target.conversation_id.clone(),
        server_msg_id,
        original_created_at_ms: target.created_at_ms,
        new_body_text,
        timeline_epoch: u32::try_from(target.timeline_epoch).unwrap_or(1),
        seq_id: u64::try_from(seq_id).unwrap_or(0),
    })
}

pub(super) fn build_revoke_request(
    target: &MessageRow,
    server_msg_id: String,
) -> Result<proto::RevokeMessageRequest, TransportError> {
    let seq_id = target.seq_id.ok_or_else(|| {
        TransportError::new(
            CoreErrorCode::Conflict,
            "cannot revoke uncommitted message without seq_id",
        )
    })?;
    Ok(proto::RevokeMessageRequest {
        conversation_id: target.conversation_id.clone(),
        server_msg_id,
        original_created_at_ms: target.created_at_ms,
        timeline_epoch: u32::try_from(target.timeline_epoch).unwrap_or(1),
        seq_id: u64::try_from(seq_id).unwrap_or(0),
    })
}

pub(super) fn decode_outbox_payload(
    item: &OutboxItemRow,
) -> Result<proto::WirePayload, TransportError> {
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

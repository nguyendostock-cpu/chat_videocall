//! Length-prefixed binary wire codec and mandatory HMAC-SHA256 authenticator with anti-replay
//! timestamp validation for `ClusterBroker` inter-node TCP Pub/Sub (`US-043`, `ADR-010`, `SEC-G4-M02`).

use bytes::{BufMut as _, Bytes, BytesMut};
use prost::Message as _;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::{Redacted, compute_hmac_sha256, verify_hmac_sha256};
use chat_proto::v1 as proto;

use super::domain::{BrokerEvent, BrokerTopic, SessionRevokedSignal};

/// Maximum framed payload accepted on a `ClusterBroker` TCP stream (`256 KiB`).
pub const MAX_CLUSTER_FRAME_BYTES: usize = 256 * 1024;
/// Minimum required byte length of `CLUSTER_SHARED_SECRET` (`SEC-G4-M02`).
pub(super) const MIN_CLUSTER_SECRET_BYTES: usize = 32;
/// Maximum allowed clock skew / replay window in milliseconds (`<= 60_000 ms`, `SEC-G4-M02`).
pub(super) const MAX_CLUSTER_FRAME_SKEW_MS: u64 = 60_000;

const WIRE_VERSION_1: u8 = 1;
const FLAG_HMAC_SHA256: u8 = 0x01;
const HMAC_TAG_LEN: usize = 32;

const TOPIC_CONVERSATION: u8 = 1;
const TOPIC_USER: u8 = 2;
const TOPIC_SESSION_REVOCATIONS: u8 = 3;

const EVT_MESSAGE_DELIVERED: u8 = 1;
const EVT_MESSAGE_EDITED: u8 = 2;
const EVT_MESSAGE_REVOKED: u8 = 3;
const EVT_READ_RECEIPT: u8 = 4;
const EVT_CONVERSATION_UPDATED: u8 = 5;
const EVT_USER_BLOCK_SYNCED: u8 = 6;
const EVT_TYPING: u8 = 7;
const EVT_SESSION_REVOKED: u8 = 8;

/// Decoded inter-node pub/sub frame carried over `ClusterBroker` TCP links.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ClusterWireFrame {
    pub(super) origin_node_id: String,
    pub(super) published_at_ms: i64,
    pub(super) topic: BrokerTopic,
    pub(super) event: BrokerEvent,
}

/// Validates that a cluster HMAC shared secret is present, `>= 32` chars, and not a placeholder.
pub(super) fn require_valid_cluster_secret(
    shared_secret: Option<&Redacted<String>>,
) -> Result<&[u8], AppError> {
    let Some(secret) = shared_secret else {
        return Err(wire_err(
            "cluster shared_secret is required for HMAC-SHA256 authentication",
        ));
    };
    let raw = secret.expose();
    if raw.trim().len() < MIN_CLUSTER_SECRET_BYTES {
        return Err(wire_err("cluster shared_secret must be at least 32 bytes"));
    }
    if raw.to_ascii_uppercase().contains("CHANGE_ME") {
        return Err(wire_err(
            "cluster shared_secret must not contain placeholder 'CHANGE_ME'",
        ));
    }
    Ok(raw.as_bytes())
}

/// Encodes `frame` into a length-prefixed (`u32 BE`) TCP payload with mandatory HMAC-SHA256 tag.
pub(super) fn encode_wire_frame(
    frame: &ClusterWireFrame,
    shared_secret: Option<&Redacted<String>>,
) -> Result<Bytes, AppError> {
    let secret = require_valid_cluster_secret(shared_secret)?;
    let origin_bytes = frame.origin_node_id.as_bytes();
    let origin_len = u16::try_from(origin_bytes.len()).map_err(|_| AppError::InvalidInput {
        message: "cluster origin_node_id exceeds u16::MAX".to_owned(),
    })?;
    let (event_tag, event_payload) = encode_broker_event(&frame.event)?;
    let event_len = u32::try_from(event_payload.len()).map_err(|_| AppError::PayloadTooLarge {
        message: "cluster event payload exceeds u32::MAX".to_owned(),
    })?;

    let mut body = BytesMut::with_capacity(64 + origin_bytes.len() + event_payload.len());
    body.put_u8(WIRE_VERSION_1);
    body.put_u8(FLAG_HMAC_SHA256);
    body.put_u16(origin_len);
    body.put_slice(origin_bytes);
    body.put_i64(frame.published_at_ms);
    encode_topic(&mut body, frame.topic);
    body.put_u8(event_tag);
    body.put_u32(event_len);
    body.put_slice(&event_payload);

    let tag = compute_hmac_sha256(secret, &body);
    body.put_slice(&tag);

    if body.len() > MAX_CLUSTER_FRAME_BYTES {
        return Err(AppError::PayloadTooLarge {
            message: format!("cluster frame exceeds {MAX_CLUSTER_FRAME_BYTES} bytes"),
        });
    }

    let frame_len = u32::try_from(body.len()).map_err(|_| AppError::PayloadTooLarge {
        message: "cluster frame length overflow".to_owned(),
    })?;
    let mut framed = BytesMut::with_capacity(4 + body.len());
    framed.put_u32(frame_len);
    framed.put_slice(&body);
    Ok(framed.freeze())
}

/// Decodes, authenticates (mandatory HMAC-SHA256), and checks the `<= 60_000 ms` replay window
/// for a single frame body (without the 4-byte TCP length prefix).
pub(super) fn decode_wire_body_at(
    raw: &[u8],
    shared_secret: Option<&Redacted<String>>,
    now_ms: i64,
) -> Result<ClusterWireFrame, AppError> {
    let secret = require_valid_cluster_secret(shared_secret)?;
    let mut cursor = SliceCursor::new(raw);
    let version = cursor.read_u8()?;
    if version != WIRE_VERSION_1 {
        return Err(wire_err("unsupported cluster wire version"));
    }
    let flags = cursor.read_u8()?;
    if (flags & FLAG_HMAC_SHA256) == 0 {
        return Err(wire_err("missing cluster HMAC signature"));
    }
    let payload_slice = verify_and_strip_hmac(raw, secret)?;

    let mut body = SliceCursor::new(payload_slice);
    let _ = body.read_u8()?;
    let _ = body.read_u8()?;
    let origin_len = usize::from(body.read_u16()?);
    let origin_bytes = body.read_bytes(origin_len)?;
    let origin_node_id = std::str::from_utf8(origin_bytes)
        .map_err(|_| wire_err("cluster origin_node_id must be valid UTF-8"))?
        .to_owned();
    let published_at_ms = body.read_i64()?;
    if published_at_ms.abs_diff(now_ms) > MAX_CLUSTER_FRAME_SKEW_MS {
        return Err(wire_err(
            "cluster frame timestamp outside 60000ms replay window",
        ));
    }
    let topic = decode_topic(&mut body)?;
    let event_tag = body.read_u8()?;
    let event_len =
        usize::try_from(body.read_u32()?).map_err(|_| wire_err("event len overflow"))?;
    let event_bytes = body.read_bytes(event_len)?;
    let event = decode_broker_event(event_tag, event_bytes)?;

    if body.remaining() != 0 {
        return Err(wire_err("unexpected trailing bytes in cluster wire frame"));
    }

    Ok(ClusterWireFrame {
        origin_node_id,
        published_at_ms,
        topic,
        event,
    })
}

/// Reads one bounded length-prefixed frame body from `stream`. Returns `Ok(None)` on clean EOF.
pub(super) async fn read_framed_body<R: AsyncRead + Unpin>(
    stream: &mut R,
) -> Result<Option<Vec<u8>>, AppError> {
    let mut len_buf = [0_u8; 4];
    let mut read_so_far = 0;
    while read_so_far < 4 {
        let Some(slot) = len_buf.get_mut(read_so_far..) else {
            break;
        };
        let n = stream
            .read(slot)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        if n == 0 {
            if read_so_far == 0 {
                return Ok(None);
            }
            return Err(wire_err("truncated cluster frame length"));
        }
        read_so_far += n;
    }

    let frame_len = usize::try_from(u32::from_be_bytes(len_buf))
        .map_err(|_| wire_err("cluster frame length overflow"))?;
    if frame_len == 0 || frame_len > MAX_CLUSTER_FRAME_BYTES {
        return Err(wire_err("cluster frame length out of bounds"));
    }
    let mut body = vec![0_u8; frame_len];
    stream
        .read_exact(&mut body)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(Some(body))
}

/// Writes an already-framed payload to `stream` and flushes.
pub(super) async fn write_framed_bytes<W: AsyncWrite + Unpin>(
    stream: &mut W,
    framed: &[u8],
) -> Result<(), AppError> {
    stream
        .write_all(framed)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    stream
        .flush()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
}

fn verify_and_strip_hmac<'a>(raw: &'a [u8], secret: &[u8]) -> Result<&'a [u8], AppError> {
    let split_at = raw
        .len()
        .checked_sub(HMAC_TAG_LEN)
        .ok_or_else(|| wire_err("cluster frame shorter than HMAC tag"))?;
    let (body, tag) = raw.split_at(split_at);
    if !verify_hmac_sha256(secret, body, tag) {
        return Err(wire_err("cluster frame HMAC-SHA256 verification failed"));
    }
    Ok(body)
}

fn encode_topic(buf: &mut BytesMut, topic: BrokerTopic) {
    match topic {
        BrokerTopic::Conversation(id) => {
            buf.put_u8(TOPIC_CONVERSATION);
            buf.put_slice(id.as_bytes());
        }
        BrokerTopic::User(id) => {
            buf.put_u8(TOPIC_USER);
            buf.put_slice(id.as_bytes());
        }
        BrokerTopic::SessionRevocations => buf.put_u8(TOPIC_SESSION_REVOCATIONS),
    }
}

fn decode_topic(cursor: &mut SliceCursor<'_>) -> Result<BrokerTopic, AppError> {
    match cursor.read_u8()? {
        TOPIC_CONVERSATION => Ok(BrokerTopic::Conversation(cursor.read_uuid()?)),
        TOPIC_USER => Ok(BrokerTopic::User(cursor.read_uuid()?)),
        TOPIC_SESSION_REVOCATIONS => Ok(BrokerTopic::SessionRevocations),
        _ => Err(wire_err("unknown cluster broker topic tag")),
    }
}

fn encode_broker_event(event: &BrokerEvent) -> Result<(u8, Vec<u8>), AppError> {
    match event {
        BrokerEvent::MessageDelivered(m) => Ok((EVT_MESSAGE_DELIVERED, m.encode_to_vec())),
        BrokerEvent::MessageEdited(m) => Ok((EVT_MESSAGE_EDITED, m.encode_to_vec())),
        BrokerEvent::MessageRevoked(m) => Ok((EVT_MESSAGE_REVOKED, m.encode_to_vec())),
        BrokerEvent::ReadReceipt(m) => Ok((EVT_READ_RECEIPT, m.encode_to_vec())),
        BrokerEvent::ConversationUpdated(m) => Ok((EVT_CONVERSATION_UPDATED, m.encode_to_vec())),
        BrokerEvent::UserBlockSynced(m) => Ok((EVT_USER_BLOCK_SYNCED, m.encode_to_vec())),
        BrokerEvent::Typing(m) => Ok((EVT_TYPING, m.encode_to_vec())),
        BrokerEvent::SessionRevoked(sig) => {
            let reason = sig.reason.as_bytes();
            let reason_len = u16::try_from(reason.len())
                .map_err(|_| wire_err("revocation reason exceeds u16::MAX"))?;
            let mut buf = BytesMut::with_capacity(38 + reason.len());
            buf.put_slice(sig.user_id.as_bytes());
            buf.put_slice(sig.device_id.as_bytes());
            buf.put_u32(sig.revoked_session_ver);
            buf.put_u16(reason_len);
            buf.put_slice(reason);
            Ok((EVT_SESSION_REVOKED, buf.to_vec()))
        }
    }
}

fn decode_broker_event(tag: u8, bytes: &[u8]) -> Result<BrokerEvent, AppError> {
    match tag {
        EVT_MESSAGE_DELIVERED => proto::MessageItem::decode(bytes)
            .map(|m| BrokerEvent::MessageDelivered(Box::new(m)))
            .map_err(|_| wire_err("invalid MessageItem protobuf")),
        EVT_MESSAGE_EDITED => proto::MessageEditedEvent::decode(bytes)
            .map(BrokerEvent::MessageEdited)
            .map_err(|_| wire_err("invalid MessageEditedEvent protobuf")),
        EVT_MESSAGE_REVOKED => proto::MessageRevokedEvent::decode(bytes)
            .map(BrokerEvent::MessageRevoked)
            .map_err(|_| wire_err("invalid MessageRevokedEvent protobuf")),
        EVT_READ_RECEIPT => proto::ReadReceiptBroadcast::decode(bytes)
            .map(BrokerEvent::ReadReceipt)
            .map_err(|_| wire_err("invalid ReadReceiptBroadcast protobuf")),
        EVT_CONVERSATION_UPDATED => proto::ConversationEvent::decode(bytes)
            .map(BrokerEvent::ConversationUpdated)
            .map_err(|_| wire_err("invalid ConversationEvent protobuf")),
        EVT_USER_BLOCK_SYNCED => proto::UserBlockSyncEvent::decode(bytes)
            .map(BrokerEvent::UserBlockSynced)
            .map_err(|_| wire_err("invalid UserBlockSyncEvent protobuf")),
        EVT_TYPING => proto::TypingIndicator::decode(bytes)
            .map(BrokerEvent::Typing)
            .map_err(|_| wire_err("invalid TypingIndicator protobuf")),
        EVT_SESSION_REVOKED => decode_revoked_signal(bytes).map(BrokerEvent::SessionRevoked),
        _ => Err(wire_err("unknown cluster event tag")),
    }
}

fn decode_revoked_signal(bytes: &[u8]) -> Result<SessionRevokedSignal, AppError> {
    let mut cur = SliceCursor::new(bytes);
    let user_id = cur.read_uuid()?;
    let device_id = cur.read_uuid()?;
    let revoked_session_ver = cur.read_u32()?;
    let reason_len = usize::from(cur.read_u16()?);
    let reason_bytes = cur.read_bytes(reason_len)?;
    let reason = std::str::from_utf8(reason_bytes)
        .map_err(|_| wire_err("revocation reason must be valid UTF-8"))?
        .to_owned();
    Ok(SessionRevokedSignal {
        user_id,
        device_id,
        revoked_session_ver,
        reason,
    })
}

struct SliceCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> SliceCursor<'a> {
    const fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    const fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], AppError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| wire_err("cluster cursor overflow"))?;
        let slice = self
            .buf
            .get(self.pos..end)
            .ok_or_else(|| wire_err("truncated cluster wire payload"))?;
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, AppError> {
        self.read_bytes(1)?
            .first()
            .copied()
            .ok_or_else(|| wire_err("truncated u8"))
    }

    fn read_u16(&mut self) -> Result<u16, AppError> {
        let arr =
            <[u8; 2]>::try_from(self.read_bytes(2)?).map_err(|_| wire_err("truncated u16"))?;
        Ok(u16::from_be_bytes(arr))
    }

    fn read_u32(&mut self) -> Result<u32, AppError> {
        let arr =
            <[u8; 4]>::try_from(self.read_bytes(4)?).map_err(|_| wire_err("truncated u32"))?;
        Ok(u32::from_be_bytes(arr))
    }

    fn read_i64(&mut self) -> Result<i64, AppError> {
        let arr =
            <[u8; 8]>::try_from(self.read_bytes(8)?).map_err(|_| wire_err("truncated i64"))?;
        Ok(i64::from_be_bytes(arr))
    }

    fn read_uuid(&mut self) -> Result<Uuid, AppError> {
        let arr =
            <[u8; 16]>::try_from(self.read_bytes(16)?).map_err(|_| wire_err("truncated uuid"))?;
        Ok(Uuid::from_bytes(arr))
    }
}

fn wire_err(msg: &str) -> AppError {
    AppError::InvalidInput {
        message: msg.to_owned(),
    }
}

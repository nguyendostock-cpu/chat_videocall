//! Length-prefixed `WireEnvelope` framing (`u32 BE + WireEnvelope`) and server-side QUIC 0-RTT
//! anti-replay guard (`US-045`, `api-design.md` §2.3).

use bytes::{BufMut as _, Bytes, BytesMut};

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::codec::{MAX_WS_FRAME_BYTES, decode_envelope_async};

const FRAME_LENGTH_PREFIX_BYTES: usize = 4;

/// Returns `true` ONLY for strictly idempotent/read-only `WirePayload` frames permitted on
/// unconfirmed QUIC 0-RTT early data (RFC 9001 §9.2, matching `core-sdk`).
#[must_use]
pub const fn is_zero_rtt_safe_payload(payload: &proto::WirePayload) -> bool {
    matches!(
        payload.body,
        Some(
            wire_payload::Body::ClientHello(_)
                | wire_payload::Body::Ping(_)
                | wire_payload::Body::SyncWatermarksRequest(_)
                | wire_payload::Body::FetchDeltaRangeRequest(_)
                | wire_payload::Body::BatchReadAck(_)
                | wire_payload::Body::TypingIndicator(_)
        )
    )
}

/// Validates that a raw `WireEnvelope` frame received during 0-RTT early data contains ONLY
/// an idempotent payload; rejects mutating messaging/call/SFU frames to defeat replay attacks.
pub async fn verify_zero_rtt_frame_safe(raw_wire: Bytes) -> Result<(), AppError> {
    let decoded = decode_envelope_async(raw_wire).await?;
    if is_zero_rtt_safe_payload(&decoded.payload) {
        return Ok(());
    }
    Err(AppError::Conflict {
        message: "non-idempotent frame rejected on QUIC 0-RTT early data".to_owned(),
    })
}

/// Encodes a `WireEnvelope` byte slice into length-prefixed `u32 BE + payload` bytes.
pub fn encode_length_prefixed_frame(wire_bytes: &[u8]) -> Result<Bytes, AppError> {
    if wire_bytes.is_empty() {
        return Err(AppError::InvalidInput {
            message: "QUIC frame payload must not be empty".to_owned(),
        });
    }
    if wire_bytes.len() > MAX_WS_FRAME_BYTES {
        return Err(AppError::PayloadTooLarge {
            message: format!(
                "QUIC outbound frame ({} bytes) exceeds {MAX_WS_FRAME_BYTES} bytes",
                wire_bytes.len()
            ),
        });
    }
    let len_u32 = u32::try_from(wire_bytes.len()).map_err(|_| AppError::PayloadTooLarge {
        message: "QUIC frame length overflows u32".to_owned(),
    })?;
    let mut framed = BytesMut::with_capacity(FRAME_LENGTH_PREFIX_BYTES + wire_bytes.len());
    framed.put_u32(len_u32);
    framed.put_slice(wire_bytes);
    Ok(framed.freeze())
}

/// Decodes and validates a `u32 BE` QUIC frame length prefix (`1..=262_144` bytes).
pub fn decode_frame_length(header: [u8; FRAME_LENGTH_PREFIX_BYTES]) -> Result<usize, AppError> {
    let raw_len = u32::from_be_bytes(header);
    if raw_len == 0 {
        return Err(AppError::InvalidInput {
            message: "QUIC inbound frame has zero length".to_owned(),
        });
    }
    let frame_len = usize::try_from(raw_len).map_err(|_| AppError::PayloadTooLarge {
        message: "QUIC frame length overflows usize".to_owned(),
    })?;
    if frame_len > MAX_WS_FRAME_BYTES {
        return Err(AppError::PayloadTooLarge {
            message: format!(
                "QUIC inbound frame ({frame_len} bytes) exceeds {MAX_WS_FRAME_BYTES} bytes"
            ),
        });
    }
    Ok(frame_len)
}

/// Writes one length-prefixed `WireEnvelope` onto a QUIC bidirectional `SendStream`.
pub async fn write_framed_envelope(
    send: &mut quinn::SendStream,
    wire_bytes: &[u8],
) -> Result<(), String> {
    let framed = encode_length_prefixed_frame(wire_bytes).map_err(|err| err.client_message())?;
    send.write_all(&framed)
        .await
        .map_err(|err| format!("QUIC stream write failed: {err}"))
}

/// Reads one length-prefixed `WireEnvelope` from a QUIC bidirectional `RecvStream`.
///
/// Returns `None` when the peer cleanly finishes the stream on a frame boundary.
pub async fn read_framed_envelope(recv: &mut quinn::RecvStream) -> Option<Result<Bytes, String>> {
    let mut header = [0_u8; FRAME_LENGTH_PREFIX_BYTES];
    match recv.read_exact(&mut header).await {
        Ok(()) => {}
        Err(quinn::ReadExactError::FinishedEarly(0)) => return None,
        Err(err) => return Some(Err(format!("QUIC header read failed: {err}"))),
    }
    let frame_len = match decode_frame_length(header) {
        Ok(len) => len,
        Err(err) => return Some(Err(err.client_message())),
    };
    let mut body = vec![0_u8; frame_len];
    if let Err(err) = recv.read_exact(&mut body).await {
        return Some(Err(format!("QUIC payload read failed: {err}")));
    }
    Some(Ok(Bytes::from(body)))
}

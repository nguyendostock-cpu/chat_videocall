//! Protobuf `WireEnvelope` + `zstd` level-3 codec with strict input and zip-bomb caps (`WP-03`).
//!
//! Enforces `api-design.md` §2.1 & `ADR-003`:
//! - Raw inbound WebSocket binary frames are hard-capped at `262_144` bytes (256 KiB).
//! - Outbound `WirePayload` frames `>= 1_024` bytes are compressed with `zstd` level `3`
//!   when the peer advertises `supports_zstd = true`.
//! - Inbound `zstd_payload` decompression is hard-capped at `1_048_576` bytes (1 MiB) using a
//!   streaming reader (`Read::take`) so malicious zip-bombs cannot exhaust RAM.

use std::io::{Cursor, Read as _};

use bytes::Bytes;
use prost::Message as _;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::{wire_envelope, wire_payload};

/// Current supported binary WebSocket protocol version (`US-007` AC#3).
pub const CURRENT_PROTOCOL_VERSION: u32 = 1;
/// Hard ceiling for any single raw WebSocket binary frame on the wire (256 KiB).
pub const MAX_WS_FRAME_BYTES: usize = 262_144;
/// Hard ceiling for a decompressed `WirePayload` to defend against zip-bombs (1 MiB).
pub const MAX_DECOMPRESSED_BYTES: usize = 1_048_576;
/// Minimum serialized `WirePayload` size in bytes before applying `zstd` compression (1 KiB).
pub const ZSTD_COMPRESS_THRESHOLD_BYTES: usize = 1_024;
/// `zstd` compression level mandated by `api-design.md` §2.1 & `ADR-003`.
pub const ZSTD_COMPRESSION_LEVEL: i32 = 3;

/// Chunk size used when streaming-decompressing `zstd` frames (16 KiB).
const DECOMPRESS_CHUNK_BYTES: usize = 16_384;

/// Decoded WebSocket binary envelope ready for session dispatch.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedEnvelope {
    pub correlation_id: u64,
    pub sent_at_ms: i64,
    pub payload: proto::WirePayload,
    pub was_compressed: bool,
}

/// Returns `true` when `payload` is an ephemeral `TypingIndicator` eligible for early drop
/// under slow-consumer backpressure (`api-design.md` §2.1, `US-039`).
#[must_use]
pub const fn is_typing_indicator(payload: &proto::WirePayload) -> bool {
    matches!(payload.body, Some(wire_payload::Body::TypingIndicator(_)))
}

/// Synchronously encodes a `WirePayload` into a binary `WireEnvelope` frame.
///
/// Compresses with `zstd` level `3` whenever `supports_zstd` is `true` and the encoded
/// `WirePayload` length is `>= 1_024` bytes.
pub fn encode_envelope(
    correlation_id: u64,
    sent_at_ms: i64,
    payload: proto::WirePayload,
    supports_zstd: bool,
) -> Result<Bytes, AppError> {
    let encoded_len = payload.encoded_len();
    let transport = if supports_zstd && encoded_len >= ZSTD_COMPRESS_THRESHOLD_BYTES {
        let raw_payload = payload.encode_to_vec();
        let compressed = zstd::bulk::compress(&raw_payload, ZSTD_COMPRESSION_LEVEL)
            .map_err(|err| AppError::Internal(Box::new(err)))?;
        wire_envelope::Transport::ZstdPayload(compressed)
    } else {
        wire_envelope::Transport::Payload(payload)
    };

    let envelope = proto::WireEnvelope {
        correlation_id,
        sent_at_ms,
        transport: Some(transport),
    };
    let wire_bytes = envelope.encode_to_vec();
    if wire_bytes.len() > MAX_WS_FRAME_BYTES {
        return Err(AppError::PayloadTooLarge {
            message: format!(
                "encoded WebSocket frame ({} bytes) exceeds {} byte limit",
                wire_bytes.len(),
                MAX_WS_FRAME_BYTES
            ),
        });
    }
    Ok(Bytes::from(wire_bytes))
}

/// Asynchronously encodes a `WirePayload`, offloading `zstd` compression for payloads
/// `>= 1_024` bytes onto `tokio::task::spawn_blocking` so Tokio worker threads stay non-blocking.
pub async fn encode_envelope_async(
    correlation_id: u64,
    sent_at_ms: i64,
    payload: proto::WirePayload,
    supports_zstd: bool,
) -> Result<Bytes, AppError> {
    if supports_zstd && payload.encoded_len() >= ZSTD_COMPRESS_THRESHOLD_BYTES {
        tokio::task::spawn_blocking(move || {
            encode_envelope(correlation_id, sent_at_ms, payload, true)
        })
        .await
        .map_err(|err| AppError::Internal(Box::new(err)))?
    } else {
        encode_envelope(correlation_id, sent_at_ms, payload, false)
    }
}

/// Synchronously decodes a raw WebSocket binary frame with strict 256 KiB wire cap and
/// 1 MiB streaming `zstd` zip-bomb cap.
pub fn decode_envelope(raw: &[u8]) -> Result<DecodedEnvelope, AppError> {
    if raw.len() > MAX_WS_FRAME_BYTES {
        return Err(AppError::PayloadTooLarge {
            message: format!(
                "inbound WebSocket frame ({} bytes) exceeds {} byte limit",
                raw.len(),
                MAX_WS_FRAME_BYTES
            ),
        });
    }

    let envelope = proto::WireEnvelope::decode(raw).map_err(|err| AppError::InvalidInput {
        message: format!("invalid WireEnvelope protobuf: {err}"),
    })?;

    decode_transport(envelope)
}

/// Asynchronously decodes a raw WebSocket binary frame, offloading `zstd` decompression
/// onto `tokio::task::spawn_blocking` to avoid blocking the Tokio executor.
pub async fn decode_envelope_async(raw: Bytes) -> Result<DecodedEnvelope, AppError> {
    if raw.len() > MAX_WS_FRAME_BYTES {
        return Err(AppError::PayloadTooLarge {
            message: format!(
                "inbound WebSocket frame ({} bytes) exceeds {} byte limit",
                raw.len(),
                MAX_WS_FRAME_BYTES
            ),
        });
    }

    let envelope =
        proto::WireEnvelope::decode(raw.as_ref()).map_err(|err| AppError::InvalidInput {
            message: format!("invalid WireEnvelope protobuf: {err}"),
        })?;

    match envelope.transport {
        Some(wire_envelope::Transport::ZstdPayload(_)) => {
            tokio::task::spawn_blocking(move || decode_transport(envelope))
                .await
                .map_err(|err| AppError::Internal(Box::new(err)))?
        }
        _ => decode_transport(envelope),
    }
}

/// Decompresses a `zstd` frame incrementally while enforcing a hard `max_bytes` ceiling.
///
/// Uses `Read::take(max_bytes + 1)` so an attacker cannot force a huge pre-allocation
/// via a forged frame content size header or high compression ratio zip-bomb.
pub fn decompress_zstd_bounded(compressed: &[u8], max_bytes: usize) -> Result<Vec<u8>, AppError> {
    let decoder = zstd::stream::read::Decoder::new(Cursor::new(compressed)).map_err(|err| {
        AppError::InvalidInput {
            message: format!("invalid zstd stream header: {err}"),
        }
    })?;

    let limit_plus_one = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX - 1)
        .saturating_add(1);
    let mut limited_reader = decoder.take(limit_plus_one);
    let initial_cap = compressed
        .len()
        .saturating_mul(2)
        .min(max_bytes)
        .min(65_536);
    let mut out = Vec::with_capacity(initial_cap);
    let mut buf = [0_u8; DECOMPRESS_CHUNK_BYTES];

    loop {
        let read_now = limited_reader
            .read(&mut buf)
            .map_err(|err| AppError::InvalidInput {
                message: format!("zstd decompression failed: {err}"),
            })?;
        if read_now == 0 {
            break;
        }
        let next_len = out.len().saturating_add(read_now);
        if next_len > max_bytes {
            return Err(AppError::PayloadTooLarge {
                message: format!("decompressed WebSocket frame exceeds {max_bytes} byte limit"),
            });
        }
        if let Some(chunk) = buf.get(..read_now) {
            out.extend_from_slice(chunk);
        }
    }

    Ok(out)
}

fn decode_transport(envelope: proto::WireEnvelope) -> Result<DecodedEnvelope, AppError> {
    let correlation_id = envelope.correlation_id;
    let sent_at_ms = envelope.sent_at_ms;
    match envelope.transport {
        Some(wire_envelope::Transport::Payload(payload)) => Ok(DecodedEnvelope {
            correlation_id,
            sent_at_ms,
            payload,
            was_compressed: false,
        }),
        Some(wire_envelope::Transport::ZstdPayload(compressed)) => {
            let decompressed = decompress_zstd_bounded(&compressed, MAX_DECOMPRESSED_BYTES)?;
            let payload = proto::WirePayload::decode(decompressed.as_slice()).map_err(|err| {
                AppError::InvalidInput {
                    message: format!("invalid decompressed WirePayload protobuf: {err}"),
                }
            })?;
            Ok(DecodedEnvelope {
                correlation_id,
                sent_at_ms,
                payload,
                was_compressed: true,
            })
        }
        None => Err(AppError::InvalidInput {
            message: "WireEnvelope missing transport payload".to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests;

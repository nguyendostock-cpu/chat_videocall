//! Binary `WireEnvelope` Protobuf + `zstd` level-3 framing codec with 256 KiB raw frame cap
//! and 1 MiB incremental streaming decompression zip-bomb protection (`api-design.md` §2.1).

use std::io::{Cursor, Read as _};

use bytes::Bytes;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_envelope;
use prost::Message as _;

use crate::transport::{CoreErrorCode, TransportError};

/// Current supported binary WebSocket protocol version (`US-007` AC#3).
pub const CURRENT_PROTOCOL_VERSION: u32 = 1;
/// Hard ceiling for any single raw WebSocket binary frame on the wire (`256 KiB`).
pub const MAX_WS_FRAME_BYTES: usize = 262_144;
/// Hard ceiling for a decompressed `WirePayload` to defend against zip-bombs (`1 MiB`).
pub const MAX_DECOMPRESSED_BYTES: usize = 1_048_576;
/// Minimum serialized `WirePayload` size in bytes before applying `zstd` compression (`1 KiB`).
pub const ZSTD_COMPRESS_THRESHOLD_BYTES: usize = 1_024;
/// `zstd` compression level mandated by `api-design.md` §2.1 & `ADR-003`.
pub const ZSTD_COMPRESSION_LEVEL: i32 = 3;

const DECOMPRESS_CHUNK_BYTES: usize = 16_384;

/// Decoded WebSocket binary envelope ready for client dispatch.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedEnvelope {
    pub correlation_id: u64,
    pub sent_at_ms: i64,
    pub payload: proto::WirePayload,
    pub was_compressed: bool,
}

/// Synchronously encodes a `WirePayload` into a binary `WireEnvelope` frame.
///
/// Compresses with `zstd` level `3` when `supports_zstd` is `true` and encoded payload
/// length is `>= 1_024` bytes. Rejects frames exceeding `256 KiB`.
pub fn encode_envelope(
    correlation_id: u64,
    sent_at_ms: i64,
    payload: proto::WirePayload,
    supports_zstd: bool,
) -> Result<Bytes, TransportError> {
    let encoded_len = payload.encoded_len();
    let transport = if supports_zstd && encoded_len >= ZSTD_COMPRESS_THRESHOLD_BYTES {
        let raw_payload = payload.encode_to_vec();
        let compressed =
            zstd::bulk::compress(&raw_payload, ZSTD_COMPRESSION_LEVEL).map_err(|err| {
                TransportError::new(
                    CoreErrorCode::Internal,
                    format!("zstd compression failed: {err}"),
                )
            })?;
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
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!(
                "encoded WebSocket frame ({} bytes) exceeds {} byte limit",
                wire_bytes.len(),
                MAX_WS_FRAME_BYTES
            ),
        ));
    }
    Ok(Bytes::from(wire_bytes))
}

/// Asynchronously encodes a `WirePayload`, offloading `zstd` compression for frames `>= 1 KiB`
/// onto `tokio::task::spawn_blocking`.
pub async fn encode_envelope_async(
    correlation_id: u64,
    sent_at_ms: i64,
    payload: proto::WirePayload,
    supports_zstd: bool,
) -> Result<Bytes, TransportError> {
    if supports_zstd && payload.encoded_len() >= ZSTD_COMPRESS_THRESHOLD_BYTES {
        tokio::task::spawn_blocking(move || {
            encode_envelope(correlation_id, sent_at_ms, payload, true)
        })
        .await
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("ws encode blocking task failed: {err}"),
            )
        })?
    } else {
        encode_envelope(correlation_id, sent_at_ms, payload, false)
    }
}

/// Synchronously decodes a raw WebSocket binary frame enforcing the `256 KiB` raw cap and
/// `1 MiB` streaming `zstd` zip-bomb cap.
pub fn decode_envelope(raw: &[u8]) -> Result<DecodedEnvelope, TransportError> {
    let envelope = decode_raw_envelope(raw)?;
    decode_transport(envelope)
}

/// Asynchronously decodes a raw WebSocket binary frame, offloading `zstd` decompression
/// onto `tokio::task::spawn_blocking`.
pub async fn decode_envelope_async(raw: Bytes) -> Result<DecodedEnvelope, TransportError> {
    let envelope = decode_raw_envelope(raw.as_ref())?;
    match envelope.transport {
        Some(wire_envelope::Transport::ZstdPayload(_)) => {
            tokio::task::spawn_blocking(move || decode_transport(envelope))
                .await
                .map_err(|err| {
                    TransportError::new(
                        CoreErrorCode::Internal,
                        format!("ws decode blocking task failed: {err}"),
                    )
                })?
        }
        _ => decode_transport(envelope),
    }
}

/// Incrementally decompresses a `zstd` buffer while enforcing a hard `max_bytes` ceiling
/// (`Read::take(max_bytes + 1)`) to defeat zip-bombs without large pre-allocations.
pub fn decompress_zstd_bounded(
    compressed: &[u8],
    max_bytes: usize,
) -> Result<Vec<u8>, TransportError> {
    let decoder = zstd::stream::read::Decoder::new(Cursor::new(compressed)).map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("invalid zstd stream header: {err}"),
        )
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
        let read_now = limited_reader.read(&mut buf).map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("zstd decompression failed: {err}"),
            )
        })?;
        if read_now == 0 {
            break;
        }
        let next_len = out.len().saturating_add(read_now);
        if next_len > max_bytes {
            return Err(TransportError::new(
                CoreErrorCode::PayloadTooLarge,
                format!("decompressed WebSocket frame exceeds {max_bytes} byte limit"),
            ));
        }
        if let Some(chunk) = buf.get(..read_now) {
            out.extend_from_slice(chunk);
        }
    }

    Ok(out)
}

fn decode_raw_envelope(raw: &[u8]) -> Result<proto::WireEnvelope, TransportError> {
    if raw.len() > MAX_WS_FRAME_BYTES {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!(
                "inbound WebSocket frame ({} bytes) exceeds {} byte limit",
                raw.len(),
                MAX_WS_FRAME_BYTES
            ),
        ));
    }

    proto::WireEnvelope::decode(raw).map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("invalid WireEnvelope protobuf: {err}"),
        )
    })
}

fn decode_transport(envelope: proto::WireEnvelope) -> Result<DecodedEnvelope, TransportError> {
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
                TransportError::new(
                    CoreErrorCode::InvalidInput,
                    format!("invalid decompressed WirePayload protobuf: {err}"),
                )
            })?;
            Ok(DecodedEnvelope {
                correlation_id,
                sent_at_ms,
                payload,
                was_compressed: true,
            })
        }
        None => Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "WireEnvelope missing transport payload",
        )),
    }
}

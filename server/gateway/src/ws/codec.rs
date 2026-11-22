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

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use prost::Message as _;

    use chat_common::error::{AppError, ErrorCode};
    use chat_proto::v1 as proto;
    use chat_proto::v1::{wire_envelope, wire_payload};

    use super::{
        MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES, ZSTD_COMPRESSION_LEVEL, decode_envelope,
        decode_envelope_async, decompress_zstd_bounded, encode_envelope, encode_envelope_async,
        is_typing_indicator,
    };

    fn make_text_message_payload(body_len: usize) -> proto::WirePayload {
        proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageRequest(
                proto::SendMessageRequest {
                    conversation_id: "01930000-0000-7000-8000-000000000001".to_owned(),
                    client_msg_id: "01930000-0000-7000-8000-000000000002".to_owned(),
                    msg_type: proto::MessageType::Text as i32,
                    body_text: "a".repeat(body_len),
                    ..proto::SendMessageRequest::default()
                },
            )),
        }
    }

    #[test]
    fn small_payload_below_1024_bytes_is_encoded_uncompressed() {
        // Arrange
        let payload = make_text_message_payload(64);

        // Act
        let raw = encode_envelope(11, 1_700_000_000_000, payload.clone(), true)
            .expect("encode small payload");
        let wire = proto::WireEnvelope::decode(raw.as_ref()).expect("decode outer envelope");
        let decoded = decode_envelope(&raw).expect("decode envelope");

        // Assert
        assert!(matches!(
            wire.transport,
            Some(wire_envelope::Transport::Payload(_))
        ));
        assert!(!decoded.was_compressed);
        assert_eq!(decoded.correlation_id, 11);
        assert_eq!(decoded.payload, payload);
    }

    #[test]
    fn large_payload_at_least_1024_bytes_compresses_with_zstd_when_supported() {
        // Arrange
        let payload = make_text_message_payload(4_096);

        // Act
        let raw = encode_envelope(22, 1_700_000_000_000, payload.clone(), true)
            .expect("encode compressed payload");
        let wire = proto::WireEnvelope::decode(raw.as_ref()).expect("decode outer envelope");
        let decoded = decode_envelope(&raw).expect("decode envelope");

        // Assert
        assert!(matches!(
            wire.transport,
            Some(wire_envelope::Transport::ZstdPayload(_))
        ));
        assert!(raw.len() < 512, "repetitive 4 KiB payload should shrink");
        assert!(decoded.was_compressed);
        assert_eq!(decoded.correlation_id, 22);
        assert_eq!(decoded.payload, payload);
    }

    #[test]
    fn large_payload_stays_uncompressed_when_peer_disables_zstd() {
        // Arrange
        let payload = make_text_message_payload(2_048);

        // Act
        let raw = encode_envelope(33, 1_700_000_000_000, payload.clone(), false)
            .expect("encode uncompressed payload");
        let wire = proto::WireEnvelope::decode(raw.as_ref()).expect("decode outer envelope");
        let decoded = decode_envelope(&raw).expect("decode envelope");

        // Assert
        assert!(matches!(
            wire.transport,
            Some(wire_envelope::Transport::Payload(_))
        ));
        assert!(!decoded.was_compressed);
        assert_eq!(decoded.payload, payload);
    }

    #[test]
    fn inbound_frame_exceeding_256_kib_is_rejected_with_payload_too_large() {
        // Arrange
        let oversized = vec![0_u8; MAX_WS_FRAME_BYTES + 1];

        // Act
        let err = decode_envelope(&oversized).expect_err("frame > 256 KiB must fail");

        // Assert
        assert!(matches!(err, AppError::PayloadTooLarge { .. }));
        assert_eq!(err.error_code(), ErrorCode::PayloadTooLarge);
    }

    #[test]
    fn zstd_zip_bomb_exceeding_1_mib_returns_payload_too_large() {
        // Arrange: 2 MiB of zeroes compresses to a few hundred bytes (< 256 KiB wire cap)
        let bomb_plain = vec![0_u8; MAX_DECOMPRESSED_BYTES * 2];
        let compressed =
            zstd::bulk::compress(&bomb_plain, ZSTD_COMPRESSION_LEVEL).expect("compress bomb");
        assert!(compressed.len() < MAX_WS_FRAME_BYTES);

        let envelope = proto::WireEnvelope {
            correlation_id: 99,
            sent_at_ms: 1_700_000_000_000,
            transport: Some(wire_envelope::Transport::ZstdPayload(compressed)),
        };
        let wire_bytes = envelope.encode_to_vec();

        // Act
        let err = decode_envelope(&wire_bytes).expect_err("zip bomb > 1 MiB must be rejected");

        // Assert
        assert!(matches!(err, AppError::PayloadTooLarge { .. }));
        assert_eq!(err.error_code(), ErrorCode::PayloadTooLarge);
    }

    #[tokio::test]
    async fn async_codec_roundtrip_and_zip_bomb_rejection() {
        // Arrange
        let payload = make_text_message_payload(8_192);
        let bomb_plain = vec![b'Z'; MAX_DECOMPRESSED_BYTES + 1];
        let bomb_compressed =
            zstd::bulk::compress(&bomb_plain, ZSTD_COMPRESSION_LEVEL).expect("compress bomb");
        let bomb_wire = Bytes::from(
            proto::WireEnvelope {
                correlation_id: 100,
                sent_at_ms: 1_700_000_000_000,
                transport: Some(wire_envelope::Transport::ZstdPayload(bomb_compressed)),
            }
            .encode_to_vec(),
        );

        // Act
        let encoded = encode_envelope_async(44, 1_700_000_000_500, payload.clone(), true)
            .await
            .expect("async encode");
        let decoded = decode_envelope_async(encoded).await.expect("async decode");
        let bomb_err = decode_envelope_async(bomb_wire)
            .await
            .expect_err("async zip bomb must fail");

        // Assert
        assert!(decoded.was_compressed);
        assert_eq!(decoded.payload, payload);
        assert_eq!(bomb_err.error_code(), ErrorCode::PayloadTooLarge);
    }

    #[test]
    fn decompress_zstd_bounded_accepts_exact_1_mib_and_rejects_1_mib_plus_one() {
        // Arrange
        let exact = vec![b'A'; MAX_DECOMPRESSED_BYTES];
        let too_big = vec![b'A'; MAX_DECOMPRESSED_BYTES + 1];
        let exact_zstd = zstd::bulk::compress(&exact, ZSTD_COMPRESSION_LEVEL).expect("compress");
        let too_big_zstd =
            zstd::bulk::compress(&too_big, ZSTD_COMPRESSION_LEVEL).expect("compress");

        // Act
        let ok = decompress_zstd_bounded(&exact_zstd, MAX_DECOMPRESSED_BYTES);
        let err = decompress_zstd_bounded(&too_big_zstd, MAX_DECOMPRESSED_BYTES);

        // Assert
        assert_eq!(
            ok.expect("exact 1 MiB allowed").len(),
            MAX_DECOMPRESSED_BYTES
        );
        assert!(matches!(err, Err(AppError::PayloadTooLarge { .. })));
    }

    #[test]
    fn is_typing_indicator_identifies_only_typing_frames() {
        // Arrange
        let typing = proto::WirePayload {
            body: Some(wire_payload::Body::TypingIndicator(
                proto::TypingIndicator {
                    conversation_id: "c1".to_owned(),
                    user_id: "u1".to_owned(),
                    is_typing: true,
                },
            )),
        };
        let msg = make_text_message_payload(10);

        // Act & Assert
        assert!(is_typing_indicator(&typing));
        assert!(!is_typing_indicator(&msg));
    }
}

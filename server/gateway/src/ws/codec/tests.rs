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
    let too_big_zstd = zstd::bulk::compress(&too_big, ZSTD_COMPRESSION_LEVEL).expect("compress");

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

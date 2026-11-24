//! Length-prefixed `WireEnvelope` framing over bidirectional QUIC streams (`u32 BE + WireEnvelope`)
//! and 0-RTT Anti-Replay Guard (`US-045`, `api-design.md` §2.3).

use std::sync::atomic::{AtomicBool, Ordering};

use bytes::{BufMut as _, Bytes, BytesMut};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::transport::ws_client::MAX_WS_FRAME_BYTES;
use crate::transport::{CoreErrorCode, TransportError};

/// Canonical QUIC ALPN protocol identifier (`api-design.md` §2.3, `QuicConfig`).
pub const QUIC_ALPN_PROTOCOL: &str = "chat-v1-quic";
/// `ClientHello.capabilities` flag advertising Phase 4 E2EE support.
pub const CAPABILITY_E2EE_V1: &str = "E2EE_V1";
/// `ClientHello.capabilities` flag advertising QUIC `WireEnvelope` transport support.
pub const CAPABILITY_QUIC_WEBTRANSPORT: &str = "QUIC_WEBTRANSPORT";
/// `ClientHello.capabilities` flag advertising Mars Smart Heartbeat (`45s..300s`).
pub const CAPABILITY_SMART_HEARTBEAT: &str = "SMART_HEARTBEAT";

const FRAME_LENGTH_PREFIX_BYTES: usize = 4;

/// Decision produced by [`ZeroRttReplayGuard`] before sending an outbound payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZeroRttDecision {
    /// 1-RTT handshake is confirmed; any valid `WirePayload` may be sent immediately.
    AllowDirect,
    /// Handshake is still in 0-RTT early data, and the payload is strictly idempotent.
    AllowZeroRtt,
    /// Payload is non-idempotent and cannot be sent on 0-RTT early data (must wait for 1-RTT).
    RejectReplayRisk,
}

/// Enforces RFC 9001 §9.2 0-RTT anti-replay protection on outbound QUIC frames (`US-045`).
///
/// Only strictly idempotent control/read/ack frames may be transmitted while in 0-RTT early data.
/// All state-mutating messaging and call-signaling frames are blocked until 1-RTT completes.
#[derive(Debug)]
pub struct ZeroRttReplayGuard {
    zero_rtt_enabled: bool,
    handshake_confirmed: AtomicBool,
}

impl ZeroRttReplayGuard {
    /// Creates a guard starting in pre-handshake state (`handshake_confirmed = false`).
    #[must_use]
    pub const fn new(zero_rtt_enabled: bool) -> Self {
        Self {
            zero_rtt_enabled,
            handshake_confirmed: AtomicBool::new(false),
        }
    }

    /// Marks the QUIC + `ServerHello` 1-RTT handshake as confirmed, allowing all frames.
    pub fn mark_handshake_confirmed(&self) {
        self.handshake_confirmed.store(true, Ordering::Release);
    }

    /// Returns `true` once 1-RTT confirmation has completed.
    #[must_use]
    pub fn is_handshake_confirmed(&self) -> bool {
        self.handshake_confirmed.load(Ordering::Acquire)
    }

    /// Evaluates whether `payload` is permitted under the current 0-RTT / 1-RTT handshake state.
    #[must_use]
    pub fn evaluate(&self, payload: &proto::WirePayload) -> ZeroRttDecision {
        if self.is_handshake_confirmed() {
            return ZeroRttDecision::AllowDirect;
        }
        if self.zero_rtt_enabled && is_zero_rtt_safe_payload(payload) {
            return ZeroRttDecision::AllowZeroRtt;
        }
        ZeroRttDecision::RejectReplayRisk
    }

    /// Validates `payload`, returning `Conflict` if sending during 0-RTT would risk replay.
    pub fn enforce(&self, payload: &proto::WirePayload) -> Result<ZeroRttDecision, TransportError> {
        let decision = self.evaluate(payload);
        if decision == ZeroRttDecision::RejectReplayRisk {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "non-idempotent frame rejected on QUIC 0-RTT early data (anti-replay guard)",
            )
            .with_retryable(true));
        }
        Ok(decision)
    }
}

/// Returns `true` ONLY for strictly idempotent / read-only `WirePayload` frames safe on 0-RTT.
///
/// Explicitly rejects state-mutating frames (`SendMessageRequest`, `EditMessageRequest`,
/// `RevokeMessageRequest`, all `Call*` and `SfuControlRequest` frames) to defeat replay attacks.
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

/// Validates that `payload` is safe to transmit on QUIC 0-RTT early data.
pub fn validate_zero_rtt_payload(payload: &proto::WirePayload) -> Result<(), TransportError> {
    if is_zero_rtt_safe_payload(payload) {
        return Ok(());
    }
    Err(TransportError::new(
        CoreErrorCode::Conflict,
        "frame is not idempotent and cannot be sent on QUIC 0-RTT",
    )
    .with_retryable(true))
}

/// Encodes a `WireEnvelope` byte slice into length-prefixed `u32 BE + payload` bytes.
pub fn encode_length_prefixed_frame(wire_bytes: &[u8]) -> Result<Bytes, TransportError> {
    if wire_bytes.is_empty() {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "QUIC frame payload must not be empty",
        ));
    }
    if wire_bytes.len() > MAX_WS_FRAME_BYTES {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!(
                "QUIC outbound frame ({} bytes) exceeds {} byte limit",
                wire_bytes.len(),
                MAX_WS_FRAME_BYTES
            ),
        ));
    }
    let len_u32 = u32::try_from(wire_bytes.len()).map_err(|_| {
        TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            "QUIC frame length overflows u32",
        )
    })?;
    let mut framed = BytesMut::with_capacity(FRAME_LENGTH_PREFIX_BYTES + wire_bytes.len());
    framed.put_u32(len_u32);
    framed.put_slice(wire_bytes);
    Ok(framed.freeze())
}

/// Decodes and validates a `u32 BE` QUIC frame length header (`1..=262_144` bytes).
pub fn decode_frame_length(
    header: [u8; FRAME_LENGTH_PREFIX_BYTES],
) -> Result<usize, TransportError> {
    let raw_len = u32::from_be_bytes(header);
    if raw_len == 0 {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "QUIC inbound frame has zero length",
        ));
    }
    let frame_len = usize::try_from(raw_len).map_err(|_| {
        TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            "QUIC inbound frame length overflows platform usize",
        )
    })?;
    if frame_len > MAX_WS_FRAME_BYTES {
        return Err(TransportError::new(
            CoreErrorCode::PayloadTooLarge,
            format!(
                "QUIC inbound frame ({frame_len} bytes) exceeds {MAX_WS_FRAME_BYTES} byte limit"
            ),
        ));
    }
    Ok(frame_len)
}

/// Writes a single length-prefixed `WireEnvelope` frame onto a QUIC `SendStream`.
pub async fn write_framed_envelope(
    send: &mut quinn::SendStream,
    wire_bytes: &[u8],
) -> Result<(), TransportError> {
    let framed = encode_length_prefixed_frame(wire_bytes)?;
    send.write_all(&framed).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            format!("QUIC stream write failed: {err}"),
        )
    })
}

/// Reads a single length-prefixed `WireEnvelope` frame from a QUIC `RecvStream`.
pub async fn read_framed_envelope(recv: &mut quinn::RecvStream) -> Result<Bytes, TransportError> {
    let mut header = [0_u8; FRAME_LENGTH_PREFIX_BYTES];
    recv.read_exact(&mut header).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            format!("QUIC stream header read failed: {err}"),
        )
    })?;
    let frame_len = decode_frame_length(header)?;
    let mut body = vec![0_u8; frame_len];
    recv.read_exact(&mut body).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            format!("QUIC stream payload read failed: {err}"),
        )
    })?;
    Ok(Bytes::from(body))
}

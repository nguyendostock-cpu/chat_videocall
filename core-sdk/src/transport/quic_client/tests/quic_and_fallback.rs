//! Unit tests for QUIC framing, 0-RTT anti-replay guard, loopback QUIC handshake, and fallback race.

use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::secrets::SecretString;
use crate::transport::ws_client::{MAX_WS_FRAME_BYTES, WsTransport as _};
use crate::transport::{CoreErrorCode, WsLifecycleState};

use super::super::{
    DEFAULT_QUIC_FALLBACK_DEADLINE_MS, FallbackRaceAction, FallbackRacePolicy, QuicClientConfig,
    QuicClientHandle, RaceAttemptState, TransportAttemptStatus, ZeroRttDecision,
    ZeroRttReplayGuard, decode_frame_length, encode_length_prefixed_frame,
    is_zero_rtt_safe_payload,
};
use super::fixtures::{generate_localhost_cert_bundle, spawn_mock_quic_server};

#[test]
fn quic_length_prefixed_framing_roundtrips_and_enforces_256kib_cap() {
    // Arrange
    let payload = vec![0xAB_u8; 256];
    let oversized = vec![0xCD_u8; MAX_WS_FRAME_BYTES + 1];

    // Act
    let framed = encode_length_prefixed_frame(&payload).expect("encode ok");
    let hdr = [framed[0], framed[1], framed[2], framed[3]];
    let decoded_len = decode_frame_length(hdr).expect("decode len");
    let empty_err = encode_length_prefixed_frame(&[]).expect_err("empty rejected");
    let big_err = encode_length_prefixed_frame(&oversized).expect_err("oversized rejected");
    let zero_hdr_err = decode_frame_length([0, 0, 0, 0]).expect_err("zero len rejected");

    // Assert
    assert_eq!(decoded_len, 256);
    assert_eq!(&framed[4..], payload.as_slice());
    assert_eq!(empty_err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(big_err.code(), CoreErrorCode::PayloadTooLarge);
    assert_eq!(zero_hdr_err.code(), CoreErrorCode::InvalidInput);
}

#[test]
fn zero_rtt_anti_replay_guard_allows_only_idempotent_frames_before_1rtt() {
    // Arrange
    let guard = ZeroRttReplayGuard::new(true);
    let idempotent_sync = proto::WirePayload {
        body: Some(wire_payload::Body::SyncWatermarksRequest(
            proto::SyncWatermarksRequest::default(),
        )),
    };
    let idempotent_ping = proto::WirePayload {
        body: Some(wire_payload::Body::Ping(proto::Ping { seq: 1 })),
    };
    let non_idempotent_send = proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest {
                conversation_id: "c-1".to_owned(),
                client_msg_id: "m-1".to_owned(),
                msg_type: proto::MessageType::Text as i32,
                body_text: "hello".to_owned(),
                ..proto::SendMessageRequest::default()
            },
        )),
    };
    let non_idempotent_call = proto::WirePayload {
        body: Some(wire_payload::Body::CallInvite(proto::CallInvite::default())),
    };

    // Act & Assert: before 1-RTT confirmation
    assert!(is_zero_rtt_safe_payload(&idempotent_sync));
    assert!(!is_zero_rtt_safe_payload(&non_idempotent_send));
    assert_eq!(
        guard.evaluate(&idempotent_sync),
        ZeroRttDecision::AllowZeroRtt
    );
    assert_eq!(
        guard.evaluate(&idempotent_ping),
        ZeroRttDecision::AllowZeroRtt
    );
    assert_eq!(
        guard.evaluate(&non_idempotent_send),
        ZeroRttDecision::RejectReplayRisk
    );
    let err = guard
        .enforce(&non_idempotent_call)
        .expect_err("call invite must be blocked on 0-RTT");
    assert_eq!(err.code(), CoreErrorCode::Conflict);

    // Act & Assert: after 1-RTT confirmation all frames pass directly
    guard.mark_handshake_confirmed();
    assert_eq!(
        guard.evaluate(&non_idempotent_send),
        ZeroRttDecision::AllowDirect
    );
    assert_eq!(
        guard.evaluate(&non_idempotent_call),
        ZeroRttDecision::AllowDirect
    );
}

#[test]
fn fallback_race_policy_caps_deadline_at_2000ms_and_triggers_parallel_wss() {
    // Arrange
    let policy = FallbackRacePolicy {
        total_deadline_ms: 9_999,
        quic_head_start_ms: 600,
    }
    .normalized();

    // Act & Assert
    assert_eq!(policy.total_deadline_ms, DEFAULT_QUIC_FALLBACK_DEADLINE_MS);
    assert_eq!(
        policy.evaluate_at(RaceAttemptState {
            quic: TransportAttemptStatus::Pending,
            wss: TransportAttemptStatus::Pending,
            elapsed_ms: 200,
        }),
        FallbackRaceAction::WaitForQuicOnly
    );
    assert_eq!(
        policy.evaluate_at(RaceAttemptState {
            quic: TransportAttemptStatus::Pending,
            wss: TransportAttemptStatus::Pending,
            elapsed_ms: 600,
        }),
        FallbackRaceAction::StartParallelWssFallback
    );
    assert_eq!(
        policy.evaluate_at(RaceAttemptState {
            quic: TransportAttemptStatus::Failed,
            wss: TransportAttemptStatus::Pending,
            elapsed_ms: 50,
        }),
        FallbackRaceAction::StartParallelWssFallback
    );
    assert_eq!(
        policy.evaluate_at(RaceAttemptState {
            quic: TransportAttemptStatus::Pending,
            wss: TransportAttemptStatus::Ready,
            elapsed_ms: 950,
        }),
        FallbackRaceAction::SelectWssFallback { elapsed_ms: 950 }
    );
    assert_eq!(
        policy.evaluate_at(RaceAttemptState {
            quic: TransportAttemptStatus::Pending,
            wss: TransportAttemptStatus::Pending,
            elapsed_ms: 2_000,
        }),
        FallbackRaceAction::FailDeadlineExceeded
    );
}

#[tokio::test]
async fn quic_client_connects_loopback_exchanges_wire_envelopes_and_shuts_down_cleanly() {
    // Arrange
    let bundle = generate_localhost_cert_bundle();
    let (addr, srv_ep, srv_task) = spawn_mock_quic_server(&bundle);
    let mut cfg = QuicClientConfig::new(
        addr,
        "localhost",
        SecretString::new("jwt-quic-unit"),
        "dev-quic-1",
        proto::Platform::Linux,
        "0.4.0",
    );
    cfg.custom_root_certs_der = vec![bundle.ca_cert_der];
    cfg.connect_timeout = Duration::from_secs(2);

    // Act
    let (handle, mut push_rx) = QuicClientHandle::connect(cfg).await.expect("quic connect");
    let pong = handle.send_ping(42).await.expect("quic ping");
    let ack_payload = handle
        .send_request(proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageRequest(
                proto::SendMessageRequest {
                    conversation_id: "conv-q1".to_owned(),
                    client_msg_id: "cm-q1".to_owned(),
                    msg_type: proto::MessageType::Text as i32,
                    body_text: "hello over quinn QUIC".to_owned(),
                    ..proto::SendMessageRequest::default()
                },
            )),
        })
        .await
        .expect("quic send message");
    handle
        .set_lifecycle_state(WsLifecycleState::Foreground, false)
        .await;
    handle.close().await;
    let closed_ev = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
        .await
        .expect("disconnect timeout")
        .expect("disconnect event");
    srv_ep.close(0_u32.into(), b"test done");
    srv_task.abort();

    // Assert
    assert_eq!(handle.server_hello().negotiated_version, 1);
    assert!(handle.replay_guard().is_handshake_confirmed());
    assert_eq!(pong.seq, 42);
    assert!(matches!(
        ack_payload.body,
        Some(wire_payload::Body::SendMessageAck(ack)) if ack.client_msg_id == "cm-q1"
    ));
    assert!(matches!(
        closed_ev,
        crate::transport::WsPushEvent::Disconnected { .. }
    ));
    assert!(!format!("{handle:?}").contains("jwt-quic-unit"));
}

#[tokio::test]
async fn quic_client_rejects_untrusted_server_cert_fail_closed_without_custom_ca() {
    // Arrange: server with ephemeral self-signed CA; client has empty root store (SEC-G4-L01)
    let server_bundle = generate_localhost_cert_bundle();
    let unrelated_bundle = generate_localhost_cert_bundle();
    let (addr, srv_ep, srv_task) = spawn_mock_quic_server(&server_bundle);

    let mut empty_roots_cfg = QuicClientConfig::new(
        addr,
        "localhost",
        SecretString::new("jwt-quic-fail-closed"),
        "dev-quic-fc",
        proto::Platform::Linux,
        "0.4.0",
    );
    empty_roots_cfg.connect_timeout = Duration::from_secs(2);

    let mut wrong_ca_cfg = empty_roots_cfg.clone();
    wrong_ca_cfg.custom_root_certs_der = vec![unrelated_bundle.ca_cert_der];

    // Act
    let empty_res = QuicClientHandle::connect(empty_roots_cfg).await;
    let wrong_ca_res = QuicClientHandle::connect(wrong_ca_cfg).await;

    srv_ep.close(0_u32.into(), b"test done");
    srv_task.abort();

    // Assert: fail-closed TLS verification rejects untrusted certificates in both cases
    assert!(
        empty_res.is_err(),
        "empty RootCertStore must reject untrusted server cert fail-closed"
    );
    assert!(
        wrong_ca_res.is_err(),
        "mismatched custom CA must reject untrusted server cert fail-closed"
    );
}

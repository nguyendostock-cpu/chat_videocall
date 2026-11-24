//! Integration tests for Phase 4 `WP-35` (`US-045`, `US-043`, `ADR-010`):
//! 1. `quinn` QUIC -> WSS automatic fallback `<= 2.000 ms` on UDP blackhole without dropping Outbox frames.
//! 2. 0-RTT anti-replay guard blocking non-idempotent frames until 1-RTT confirmation.
//! 3. `WeChat` Mars Smart Heartbeat learning `45s..300s`, immediate `30s` reset on network switch/probe
//!    failure, and background zero-timer shutdown.
//! 4. Opt-in Zero-PII Remote Client Telemetry (`opt_in = false` default, sampling, bounded queue, 0% PII).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::net::{TcpListener, UdpSocket};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use core_sdk::secrets::SecretString;
use core_sdk::telemetry::{
    DEFAULT_TELEMETRY_OPT_IN, TelemetryCollector, TelemetryCollectorConfig, TelemetryEvent,
    TelemetryPlatform, TelemetryTransportMode,
};
use core_sdk::transport::{
    CoreErrorCode, DEFAULT_QUIC_FALLBACK_DEADLINE_MS, FallbackRaceAction, FallbackRacePolicy,
    MARS_INITIAL_PROBE_SECS, MARS_MAX_INTERVAL_SECS, MARS_SAFE_FALLBACK_SECS, QuicClientConfig,
    RaceAttemptState, SmartHeartbeatAction, SmartHeartbeatConfig, SmartHeartbeatEngine,
    SmartHeartbeatPhase, SmartHeartbeatTracker, TransportAttemptStatus, TransportConnector,
    TransportMode, WsClientConfig, WsLifecycleState, WsTransport as _, ZeroRttDecision,
    ZeroRttReplayGuard, decode_envelope_async, encode_envelope_async,
};

#[tokio::test]
async fn quic_udp_blackhole_falls_back_to_wss_within_2s_and_flushes_outbox_zero_loss() {
    // Arrange: silent UDP blackhole + healthy loopback WS server acknowledging queued Outbox items.
    let blackhole_udp = UdpSocket::bind("127.0.0.1:0").await.expect("bind udp");
    let blackhole_addr = blackhole_udp.local_addr().expect("udp addr");
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_addr = ws_listener.local_addr().expect("ws addr");
    let ws_srv = tokio::spawn(run_outbox_ack_ws_server(ws_listener, 3));

    let mut outbox_queue = build_outbox_queue(3);
    let mut quic_cfg = QuicClientConfig::new(
        blackhole_addr,
        "localhost",
        SecretString::new("jwt-fallback-test"),
        "dev-fb-1",
        proto::Platform::Android,
        "0.4.0",
    );
    quic_cfg.connect_timeout = Duration::from_millis(1_800);
    let ws_cfg = WsClientConfig::new(
        format!("ws://{ws_addr}/v1/ws"),
        SecretString::new("jwt-fallback-test"),
        "dev-fb-1",
        proto::Platform::Android,
        "0.4.0",
    );
    let connector = TransportConnector::new(FallbackRacePolicy {
        total_deadline_ms: DEFAULT_QUIC_FALLBACK_DEADLINE_MS,
        quic_head_start_ms: 350,
    });

    // Act: connect via QUIC -> auto fallback to WSS within <= 2_000 ms -> flush all Outbox frames.
    let started = Instant::now();
    let outcome = connector
        .connect(Some(quic_cfg), ws_cfg)
        .await
        .expect("fallback connect must succeed");
    let elapsed_ms = started.elapsed().as_millis();
    let acked_ids = drain_outbox_over_handle(&outcome.handle, &mut outbox_queue).await;
    outcome.handle.close().await;
    drop(blackhole_udp);
    ws_srv.await.expect("ws server join");

    // Assert
    assert_eq!(outcome.handle.mode(), TransportMode::WssFallback);
    assert_eq!(outcome.diagnostics.mode, TransportMode::WssFallback);
    assert!(
        elapsed_ms <= u128::from(DEFAULT_QUIC_FALLBACK_DEADLINE_MS),
        "fallback took {elapsed_ms} ms (> 2000 ms SLO)"
    );
    assert!(
        outcome
            .diagnostics
            .quic_fallback_ms
            .is_some_and(|ms| ms <= DEFAULT_QUIC_FALLBACK_DEADLINE_MS)
    );
    assert_eq!(
        acked_ids,
        vec!["outbox-msg-1", "outbox-msg-2", "outbox-msg-3"]
    );
    assert!(outbox_queue.is_empty());
}

fn build_outbox_queue(count: usize) -> VecDeque<proto::SendMessageRequest> {
    (1..=count)
        .map(|idx| proto::SendMessageRequest {
            conversation_id: "conv-fallback".to_owned(),
            client_msg_id: format!("outbox-msg-{idx}"),
            msg_type: proto::MessageType::Text as i32,
            body_text: format!("queued payload {idx}"),
            ..proto::SendMessageRequest::default()
        })
        .collect()
}

async fn drain_outbox_over_handle(
    handle: &core_sdk::transport::ActiveTransportHandle,
    queue: &mut VecDeque<proto::SendMessageRequest>,
) -> Vec<String> {
    let mut acked_ids = Vec::new();
    while let Some(msg) = queue.pop_front() {
        let reply = handle
            .send_request(proto::WirePayload {
                body: Some(wire_payload::Body::SendMessageRequest(msg)),
            })
            .await
            .expect("outbox send over fallback WSS");
        if let Some(wire_payload::Body::SendMessageAck(ack)) = reply.body {
            acked_ids.push(ack.client_msg_id);
        }
    }
    acked_ids
}

#[test]
fn fallback_policy_clock_injected_and_zero_rtt_anti_replay_guard_enforce_invariants() {
    // Arrange
    let policy = FallbackRacePolicy::default().normalized();
    let guard = ZeroRttReplayGuard::new(true);
    let sync_req = proto::WirePayload {
        body: Some(wire_payload::Body::SyncWatermarksRequest(
            proto::SyncWatermarksRequest::default(),
        )),
    };
    let edit_req = proto::WirePayload {
        body: Some(wire_payload::Body::EditMessageRequest(
            proto::EditMessageRequest::default(),
        )),
    };

    // Act & Assert: clock-injected race deadlines
    assert_eq!(
        policy.evaluate_at(RaceAttemptState {
            quic: TransportAttemptStatus::Pending,
            wss: TransportAttemptStatus::Pending,
            elapsed_ms: 1_999,
        }),
        FallbackRaceAction::StartParallelWssFallback
    );
    assert_eq!(
        policy.evaluate_at(RaceAttemptState {
            quic: TransportAttemptStatus::Pending,
            wss: TransportAttemptStatus::Pending,
            elapsed_ms: 2_000,
        }),
        FallbackRaceAction::FailDeadlineExceeded
    );

    // Act & Assert: 0-RTT anti-replay guard allows idempotent sync, blocks mutating Edit
    assert_eq!(guard.evaluate(&sync_req), ZeroRttDecision::AllowZeroRtt);
    assert_eq!(
        guard.enforce(&edit_req).expect_err("blocked").code(),
        CoreErrorCode::Conflict
    );
    guard.mark_handshake_confirmed();
    assert_eq!(guard.evaluate(&edit_req), ZeroRttDecision::AllowDirect);
}

#[test]
fn mars_smart_heartbeat_learns_45s_to_300s_resets_to_30s_and_honors_background_zero_timer() {
    // Arrange
    let cfg = SmartHeartbeatConfig::default().normalized();
    let tracker = SmartHeartbeatTracker::new(cfg, "wifi:home");
    let mut engine = SmartHeartbeatEngine::new(
        Duration::from_secs(MARS_INITIAL_PROBE_SECS),
        cfg,
        "wifi:home",
        0,
    );

    // Act 1: simulate repeated successful probes climbing 45s -> 75s -> ... -> 300s
    let mut now_ms = 0_u64;
    for _ in 0..6 {
        let step_ms = u64::try_from(engine.current_interval().as_millis()).expect("ms");
        now_ms += step_ms;
        assert!(matches!(
            engine.poll(now_ms),
            SmartHeartbeatAction::SendPing { .. }
        ));
        now_ms += 100;
        let next = engine.on_pong_received(now_ms);
        let learned_interval = tracker.record_probe_success();
        assert_eq!(next, learned_interval);
    }
    assert_eq!(
        engine.current_interval(),
        Duration::from_secs(MARS_MAX_INTERVAL_SECS)
    );
    assert_eq!(engine.snapshot().phase, SmartHeartbeatPhase::Stable);

    // Act 2: switch to public Wi-Fi -> immediate drop to 30s safe cadence & re-learn
    now_ms += 1_000;
    let reset_engine = engine.on_network_profile_changed("wifi:airport-public", now_ms);
    let reset_tracker = tracker.on_network_profile_changed("wifi:airport-public");
    assert_eq!(reset_engine, Duration::from_secs(MARS_SAFE_FALLBACK_SECS));
    assert_eq!(reset_tracker, Duration::from_secs(MARS_SAFE_FALLBACK_SECS));

    // Act 3: Background without active call shuts down cleanly after grace (0 timers left)
    engine.set_lifecycle(WsLifecycleState::Background, false, now_ms);
    let grace_ms = u64::try_from(cfg.background_grace_period.as_millis()).expect("grace ms");
    assert_eq!(
        engine.poll(now_ms + grace_ms),
        SmartHeartbeatAction::ShutdownBackground
    );
}

#[test]
fn telemetry_collector_is_opt_in_bounded_sampled_and_zero_pii() {
    // Arrange
    let mut cfg = TelemetryCollectorConfig::new(TelemetryPlatform::Windows, "0.4.0");
    cfg.sample_rate_bps = 2_500; // 25%
    cfg.max_queue_events = 2;
    let collector = TelemetryCollector::new(cfg);

    // Act 1: opt_in defaults to false -> 0 events accepted
    const { assert!(!DEFAULT_TELEMETRY_OPT_IN) };
    assert!(!collector.record_with_sample_roll(TelemetryEvent::cold_start(100, 400), 0));
    assert_eq!(
        collector
            .drain_batch()
            .expect_err("disabled")
            .user_hint_key(),
        "error.telemetry.disabled"
    );

    // Act 2: enable opt-in, verify sampling & bounded queue eviction + Zero-PII JSON
    collector.set_opt_in(true);
    collector.set_transport_mode(TelemetryTransportMode::WssFallback);
    assert!(!collector.record_with_sample_roll(TelemetryEvent::cold_start(101, 410), 2_500));
    assert!(collector.record_with_sample_roll(TelemetryEvent::cold_start(102, 420), 100));
    assert!(collector.record_with_sample_roll(
        TelemetryEvent::sqlite_health(103, 0, 262_144, Some(18)),
        200
    ));
    assert!(collector.record_with_sample_roll(TelemetryEvent::session_summary(104, true), 300));

    let batch = collector.drain_batch().expect("drain").expect("batch");
    let json = serde_json::to_string(&batch).expect("serialize");

    // Assert
    assert_eq!(batch.events.len(), 2);
    assert_eq!(collector.status().dropped_events, 1);
    assert!(json.contains("\"fts_p95_ms\":18"));
    assert!(json.contains("\"crash_free\":true"));
    assert!(json.contains("\"transport_mode\":\"WSS_FALLBACK\""));
    for pii in [
        "user_id",
        "device_id",
        "conversation_id",
        "email",
        "phone",
        "body_text",
        "file_path",
    ] {
        assert!(!json.contains(pii), "PII key {pii} leaked");
    }
}

async fn run_outbox_ack_ws_server(listener: TcpListener, expected_msgs: usize) {
    let (tcp, _) = listener.accept().await.expect("accept ws");
    let mut ws = tokio_tungstenite::accept_async(tcp)
        .await
        .expect("accept ws handshake");

    let hello_frame = ws.next().await.expect("hello").expect("ok");
    let WsMessage::Binary(hello_raw) = hello_frame else {
        panic!("expected binary ClientHello");
    };
    let hello_dec = decode_envelope_async(hello_raw).await.expect("decode");
    let srv_hello = encode_envelope_async(
        hello_dec.correlation_id,
        Utc::now().timestamp_millis(),
        proto::WirePayload {
            body: Some(wire_payload::Body::ServerHello(proto::ServerHello {
                negotiated_version: 1,
                server_time_ms: Utc::now().timestamp_millis(),
                heartbeat_interval_secs: 45,
                max_text_bytes: 16_384,
                max_ws_frame_bytes: 262_144,
                server_ttl_days: 14,
            })),
        },
        false,
    )
    .await
    .expect("encode hello");
    ws.send(WsMessage::Binary(srv_hello))
        .await
        .expect("send hello");

    let mut acked = 0_usize;
    while acked < expected_msgs {
        let Some(Ok(WsMessage::Binary(raw))) = ws.next().await else {
            break;
        };
        let dec = decode_envelope_async(raw).await.expect("decode msg");
        if let Some(wire_payload::Body::SendMessageRequest(req)) = dec.payload.body {
            acked += 1;
            let ack = encode_envelope_async(
                dec.correlation_id,
                Utc::now().timestamp_millis(),
                proto::WirePayload {
                    body: Some(wire_payload::Body::SendMessageAck(proto::SendMessageAck {
                        conversation_id: req.conversation_id,
                        client_msg_id: req.client_msg_id,
                        server_msg_id: format!("srv-fb-{acked}"),
                        timeline_epoch: 1,
                        seq_id: u64::try_from(acked).expect("seq"),
                        created_at_ms: Utc::now().timestamp_millis(),
                        is_duplicate: false,
                    })),
                },
                false,
            )
            .await
            .expect("encode ack");
            ws.send(WsMessage::Binary(ack)).await.expect("send ack");
        }
    }
}

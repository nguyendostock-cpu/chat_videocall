//! Unit tests for Zero-PII opt-in Remote Client Telemetry (`US-043`, `api-design.md` §3.2 H).

use std::sync::Arc;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::secrets::{KeyringSecretStore, SecretString};
use crate::transport::{CoreErrorCode, HttpClient, HttpClientConfig};

use super::{
    DEFAULT_TELEMETRY_OPT_IN, MAX_TELEMETRY_BATCH_EVENTS, TELEMETRY_SCHEMA_VERSION,
    TelemetryBatchRequest, TelemetryCollector, TelemetryCollectorConfig, TelemetryEvent,
    TelemetryEventKind, TelemetryPlatform, TelemetryTransportMode, sanitize_app_version,
    sanitize_region_hint,
};

#[test]
fn telemetry_collector_defaults_opt_in_false_and_blocks_recording_and_drain() {
    // Arrange
    let cfg = TelemetryCollectorConfig::new(TelemetryPlatform::Linux, "0.4.0");
    let collector = TelemetryCollector::new(cfg);

    // Act
    let recorded = collector.record_with_sample_roll(TelemetryEvent::cold_start(1_700_000, 420), 0);
    let drain_err = collector
        .drain_batch()
        .expect_err("drain must fail while opt-in is false");
    let status = collector.status();

    // Assert
    const { assert!(!DEFAULT_TELEMETRY_OPT_IN) };
    assert!(!recorded);
    assert!(!status.opt_in_enabled);
    assert_eq!(status.queued_events, 0);
    assert_eq!(drain_err.code(), CoreErrorCode::Forbidden);
    assert_eq!(drain_err.user_hint_key(), "error.telemetry.disabled");
}

#[test]
fn telemetry_collector_respects_sampling_rate_and_bounded_memory_eviction() {
    // Arrange
    let mut cfg = TelemetryCollectorConfig::new(TelemetryPlatform::Android, "0.4.0");
    cfg.opt_in = true;
    cfg.sample_rate_bps = 1_000; // 10%
    cfg.max_queue_events = 3;
    let collector = TelemetryCollector::new(cfg);

    // Act
    assert!(!collector.record_with_sample_roll(TelemetryEvent::cold_start(100, 300), 1_000));
    assert!(!collector.record_with_sample_roll(TelemetryEvent::cold_start(101, 310), 9_999));
    assert!(collector.record_with_sample_roll(TelemetryEvent::cold_start(102, 320), 0));
    assert!(collector.record_with_sample_roll(TelemetryEvent::cold_start(103, 330), 500));
    assert!(collector.record_with_sample_roll(TelemetryEvent::cold_start(104, 340), 999));
    assert!(collector.record_with_sample_roll(TelemetryEvent::cold_start(105, 350), 10));

    let status = collector.status();
    let batch = collector
        .drain_batch()
        .expect("drain ok")
        .expect("non-empty batch");

    // Assert
    assert_eq!(status.queued_events, 3);
    assert_eq!(status.dropped_events, 1);
    assert_eq!(batch.events.len(), 3);
    // Oldest (102) evicted when 105 arrived.
    assert_eq!(batch.events[0].recorded_at_ms, 103);
    assert_eq!(batch.events[2].recorded_at_ms, 105);
}

#[test]
fn telemetry_schema_enforces_zero_pii_and_denies_unknown_fields() {
    // Arrange
    let pii_json = r#"{
        "schema_version": 1,
        "sample_rate_bps": 1000,
        "platform": "WINDOWS",
        "app_version": "0.4.0",
        "region_hint": "ap-southeast",
        "transport_mode": "QUIC",
        "user_id": "u-secret-123",
        "events": [{"event_kind": "COLD_START", "recorded_at_ms": 1700000, "cold_start_ms": 500}]
    }"#;
    let event_pii_json = r#"{
        "event_kind": "SQLITE_HEALTH",
        "recorded_at_ms": 1700000,
        "sqlite_busy_count": 0,
        "email": "alice@example.com"
    }"#;

    // Act
    let batch_res: Result<TelemetryBatchRequest, _> = serde_json::from_str(pii_json);
    let event_res: Result<TelemetryEvent, _> = serde_json::from_str(event_pii_json);
    let sanitized_ver = sanitize_app_version("0.4.0 alice@example.com /home/user");
    let sanitized_region = sanitize_region_hint(Some("INVALID_REGION_WITH_CAPS"));

    // Assert
    assert!(batch_res.is_err(), "unknown PII fields must be rejected");
    assert!(
        event_res.is_err(),
        "unknown PII event fields must be rejected"
    );
    assert!(!sanitized_ver.contains('@'));
    assert!(!sanitized_ver.contains(' '));
    assert_eq!(sanitized_region, "auto");
}

#[test]
fn telemetry_batch_serialization_contains_only_quantitative_zero_pii_fields() {
    // Arrange
    let mut cfg = TelemetryCollectorConfig::new(TelemetryPlatform::Ios, "0.4.1");
    cfg.opt_in = true;
    cfg.sample_rate_bps = 10_000;
    cfg.region_hint = "ap-southeast".to_owned();
    cfg.transport_mode = TelemetryTransportMode::WssFallback;
    let collector = TelemetryCollector::new(cfg);

    // Act
    assert!(collector.record_with_sample_roll(TelemetryEvent::session_summary(1_000, true), 0));
    assert!(collector.record_with_sample_roll(TelemetryEvent::cold_start(1_001, 610), 0));
    assert!(collector.record_with_sample_roll(
        TelemetryEvent::sqlite_health(1_002, 0, 1_048_576, Some(22)),
        0
    ));
    assert!(collector.record_with_sample_roll(
        TelemetryEvent::transport_fallback(1_003, Some(850), Some(120)),
        0
    ));
    let batch = collector.drain_batch().expect("drain").expect("batch");
    let json = serde_json::to_string(&batch).expect("serialize");

    // Assert
    assert_eq!(batch.schema_version, TELEMETRY_SCHEMA_VERSION);
    assert_eq!(batch.events.len(), 4);
    assert_eq!(
        batch.events[0].event_kind,
        TelemetryEventKind::AppSessionSummary
    );
    assert_expected_quantitative_json(&json);
    assert_no_pii_keys(&json);
}

fn assert_expected_quantitative_json(json: &str) {
    for expected in [
        "\"crash_free\":true",
        "\"cold_start_ms\":610",
        "\"sqlite_busy_count\":0",
        "\"wal_size_bytes\":1048576",
        "\"fts_p95_ms\":22",
        "\"quic_fallback_ms\":850",
        "\"smart_heartbeat_secs\":120",
        "\"transport_mode\":\"WSS_FALLBACK\"",
    ] {
        assert!(
            json.contains(expected),
            "missing expected metric {expected}"
        );
    }
}

fn assert_no_pii_keys(json: &str) {
    for forbidden in [
        "user_id",
        "device_id",
        "conversation_id",
        "email",
        "ip",
        "body_text",
        "file_path",
    ] {
        assert!(
            !json.contains(forbidden),
            "forbidden PII key '{forbidden}' leaked into telemetry payload"
        );
    }
}

#[test]
fn telemetry_drain_caps_batch_at_50_events_and_opt_out_clears_queue() {
    // Arrange
    let mut cfg = TelemetryCollectorConfig::new(TelemetryPlatform::Macos, "0.4.0");
    cfg.opt_in = true;
    cfg.sample_rate_bps = 10_000;
    cfg.max_queue_events = 80;
    let collector = TelemetryCollector::new(cfg);

    for idx in 1..=65_i64 {
        assert!(collector.record_with_sample_roll(TelemetryEvent::cold_start(idx, 200), 0));
    }

    // Act
    let first_batch = collector.drain_batch().expect("drain 1").expect("batch 1");
    assert_eq!(first_batch.events.len(), MAX_TELEMETRY_BATCH_EVENTS);
    assert_eq!(collector.status().queued_events, 15);
    collector.set_opt_in(false);

    // Assert
    assert_eq!(collector.status().queued_events, 0);
    assert!(collector.drain_batch().is_err());
}

#[tokio::test]
async fn telemetry_collector_flushes_to_http_and_requeues_on_service_unavailable() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        // Attempt 1: 503 retryable -> client requeues events
        let (mut s1, _) = listener.accept().await.expect("accept 1");
        let req1 = read_http_req(&mut s1).await;
        assert!(req1.starts_with("POST /api/v1/telemetry/client-events "));
        let body1 = r#"{"error_code":"SERVICE_UNAVAILABLE","message":"queue busy"}"#;
        let raw1 = format!(
            "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body1}",
            body1.len()
        );
        s1.write_all(raw1.as_bytes()).await.expect("write 1");

        // Attempt 2: 202 Accepted
        let (mut s2, _) = listener.accept().await.expect("accept 2");
        let req2 = read_http_req(&mut s2).await;
        assert!(req2.starts_with("POST /api/v1/telemetry/client-events "));
        let body2 = r#"{"accepted_count":2,"dropped_count":0}"#;
        let raw2 = format!(
            "HTTP/1.1 202 Accepted\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body2}",
            body2.len()
        );
        s2.write_all(raw2.as_bytes()).await.expect("write 2");
    });

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("telemetry-http"));
    let http =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    http.set_session_credentials(
        Some(SecretString::new("jwt-telemetry")),
        Some("dev-1".to_owned()),
    );

    let mut cfg = TelemetryCollectorConfig::new(TelemetryPlatform::Windows, "0.4.0");
    cfg.opt_in = true;
    cfg.sample_rate_bps = 10_000;
    let collector = TelemetryCollector::new(cfg);
    assert!(collector.record_with_sample_roll(TelemetryEvent::cold_start(5_000, 410), 0));
    assert!(collector.record_with_sample_roll(TelemetryEvent::session_summary(5_001, true), 0));

    // Act
    let err = collector
        .flush_to_http(&http, 6_000)
        .await
        .expect_err("503 should fail and requeue");
    assert_eq!(err.code(), CoreErrorCode::ServiceUnavailable);
    assert_eq!(collector.status().queued_events, 2);

    let ok = collector
        .flush_to_http(&http, 7_000)
        .await
        .expect("retry flush succeeds");
    server.await.expect("server join");

    // Assert
    assert_eq!(ok.accepted_count, 2);
    assert_eq!(ok.dropped_count, 0);
    assert_eq!(collector.status().queued_events, 0);
    assert_eq!(collector.status().last_flushed_at_ms, Some(7_000));
}

async fn read_http_req(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0_u8; 512];
    loop {
        let n = sock.read(&mut tmp).await.expect("read");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let hdr = String::from_utf8_lossy(&buf[..pos]);
            let len = hdr
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if buf.len() >= pos + 4 + len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

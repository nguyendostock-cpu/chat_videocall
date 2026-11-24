//! Unit tests for Zero-PII client telemetry validation, `403`, `400`, `429`, and bounded backpressure.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Request, StatusCode};
use chrono::{TimeZone as _, Utc};
use serde_json::{Value, json};
use tokio::sync::watch;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::TelemetryConfig;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};

use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

use super::{
    InMemoryTelemetryRepository, TELEMETRY_CLIENT_EVENTS_PATH, TelemetryIngestResponse,
    TelemetryState, router, spawn_telemetry_ingest_worker,
};

const NOW_UNIX: i64 = 1_760_000_000;

#[derive(Clone)]
struct TestState {
    telemetry: TelemetryState,
    jwt: AuthJwtState,
}

impl FromRef<TestState> for TelemetryState {
    fn from_ref(s: &TestState) -> Self {
        s.telemetry.clone()
    }
}

impl FromRef<TestState> for AuthJwtState {
    fn from_ref(s: &TestState) -> Self {
        s.jwt.clone()
    }
}

fn enabled_telemetry_cfg() -> TelemetryConfig {
    TelemetryConfig {
        enabled: true,
        ..TelemetryConfig::default()
    }
}

fn build_app(cfg: TelemetryConfig) -> (Router, String, Arc<InMemoryTelemetryRepository>) {
    let now = Utc.timestamp_opt(NOW_UNIX, 0).unwrap();
    let clock = Arc::new(FixedClock::new(now));
    let codec = Arc::new(Ed25519JwtCodec::from_seed([0x41; 32], "gw", "client"));
    let jwt = AuthJwtState::new(
        Arc::clone(&codec),
        Arc::new(MokaSessionRevocationCache::default()),
        clock.clone(),
    );
    let token = codec
        .issue_access_token(
            Uuid::now_v7(),
            Uuid::now_v7(),
            1,
            NOW_UNIX,
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap()
        .expose()
        .clone();
    let repo = Arc::new(InMemoryTelemetryRepository::new());
    let (telemetry, rx) = TelemetryState::new(cfg, Arc::new(RateLimitState::new()), clock);
    let (_drain_tx, drain_rx) = watch::channel(false);
    let _worker = spawn_telemetry_ingest_worker(rx, repo.clone(), drain_rx);
    let app = router::<TestState>().with_state(TestState { telemetry, jwt });
    (app, token, repo)
}

fn valid_batch_json() -> Value {
    json!({
        "schema_version": 1,
        "sample_rate_bps": 1000,
        "platform": "WINDOWS",
        "app_version": "0.4.0",
        "region_hint": "ap-southeast",
        "transport_mode": "WSS_FALLBACK",
        "events": [{
            "event_kind": "COLD_START",
            "recorded_at_ms": NOW_UNIX * 1000,
            "cold_start_ms": 420
        }]
    })
}

async fn post_json(app: &Router, token: &str, payload: &Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(TELEMETRY_CLIENT_EVENTS_PATH)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    (status, body)
}

#[tokio::test]
async fn valid_batch_returns_202_and_flushes_zero_pii_row() {
    let (app, token, repo) = build_app(enabled_telemetry_cfg());
    let (status, body) = post_json(&app, &token, &valid_batch_json()).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let parsed: TelemetryIngestResponse = serde_json::from_value(body).unwrap();
    assert_eq!(parsed.accepted_count, 1);
    assert_eq!(parsed.dropped_count, 0);

    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    let rows = repo.snapshot().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cold_start_ms, Some(420));
    assert_eq!(rows[0].region_hint, "ap-southeast");
}

#[tokio::test]
async fn unknown_pii_field_returns_400_invalid_input() {
    let (app, token, _repo) = build_app(enabled_telemetry_cfg());
    let mut payload = valid_batch_json();
    payload
        .as_object_mut()
        .unwrap()
        .insert("user_id".to_owned(), json!("leak-attempt"));

    let (status, body) = post_json(&app, &token, &payload).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error_code"], "INVALID_INPUT");
}

#[tokio::test]
async fn disabled_telemetry_returns_403_forbidden() {
    let cfg = TelemetryConfig {
        enabled: false,
        ..TelemetryConfig::default()
    };
    let (app, token, _repo) = build_app(cfg);
    let (status, body) = post_json(&app, &token, &valid_batch_json()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error_code"], "FORBIDDEN");
}

#[tokio::test]
async fn saturated_queue_drops_gracefully_with_202_and_device_rate_limit_enforces_12_per_min() {
    let now = Utc.timestamp_opt(NOW_UNIX, 0).unwrap();
    let clock = Arc::new(FixedClock::new(now));
    let codec = Arc::new(Ed25519JwtCodec::from_seed([0x42; 32], "gw", "client"));
    let jwt = AuthJwtState::new(
        Arc::clone(&codec),
        Arc::new(MokaSessionRevocationCache::default()),
        clock.clone(),
    );
    let token = codec
        .issue_access_token(
            Uuid::now_v7(),
            Uuid::now_v7(),
            1,
            NOW_UNIX,
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap()
        .expose()
        .clone();
    let cfg = TelemetryConfig {
        enabled: true,
        queue_capacity: 1,
        ..TelemetryConfig::default()
    };
    let (telemetry, _rx_held_unconsumed) =
        TelemetryState::new(cfg, Arc::new(RateLimitState::new()), clock);
    let app = router::<TestState>().with_state(TestState { telemetry, jwt });

    let (s1, b1) = post_json(&app, &token, &valid_batch_json()).await;
    assert_eq!(s1, StatusCode::ACCEPTED);
    assert_eq!(b1["accepted_count"], 1);

    let (s2, b2) = post_json(&app, &token, &valid_batch_json()).await;
    assert_eq!(s2, StatusCode::ACCEPTED);
    assert_eq!(b2["dropped_count"], 1);

    for _ in 0..10 {
        let (s, _) = post_json(&app, &token, &valid_batch_json()).await;
        assert_eq!(s, StatusCode::ACCEPTED);
    }
    let (s13, b13) = post_json(&app, &token, &valid_batch_json()).await;
    assert_eq!(s13, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(b13["error_code"], "RATE_LIMITED");
}

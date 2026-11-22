use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use metrics_exporter_prometheus::PrometheusBuilder;
use serde_json::Value;
use tower::ServiceExt as _;

use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::error::AppError;

use super::{
    ProbesState, PrometheusMetricsRenderer, ReadinessProbe, metrics_router, public_probes_router,
};

#[derive(Debug)]
struct MockDbProbe {
    healthy: AtomicBool,
}

#[async_trait]
impl ReadinessProbe for MockDbProbe {
    async fn check_database(&self) -> Result<(), AppError> {
        if self.healthy.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(AppError::ExternalUnavailable { service: "db" })
        }
    }
}

fn build_probes_harness() -> (Arc<RuntimeConfigStore>, Arc<MockDbProbe>, ProbesState) {
    let store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
    let db_probe = Arc::new(MockDbProbe {
        healthy: AtomicBool::new(true),
    });
    let recorder = PrometheusBuilder::new().build_recorder();
    let renderer = Arc::new(PrometheusMetricsRenderer::new(recorder.handle()));
    let state = ProbesState::new(
        Arc::clone(&store),
        Arc::clone(&db_probe) as Arc<dyn ReadinessProbe>,
        renderer,
    );
    (store, db_probe, state)
}

async fn get_probe(app: &axum::Router, uri: &str) -> axum::response::Response {
    app.clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn healthz_and_readyz_reflect_draining_and_db_health() {
    // Arrange
    let (store, db_probe, state) = build_probes_harness();
    let app = public_probes_router().with_state(state);

    // Act 1: healthy + not draining
    let res_healthz = get_probe(&app, "/healthz").await;
    let res_ready_ok = get_probe(&app, "/readyz").await;

    // Act 2: DB down -> 503
    db_probe.healthy.store(false, Ordering::Release);
    let res_db_down = get_probe(&app, "/readyz").await;

    // Act 3: draining -> 503 draining even if DB healthy
    db_probe.healthy.store(true, Ordering::Release);
    store.set_draining(true);
    let res_draining = get_probe(&app, "/readyz").await;

    // Assert
    assert_eq!(res_healthz.status(), StatusCode::OK);
    assert_eq!(res_ready_ok.status(), StatusCode::OK);
    assert_eq!(res_db_down.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res_draining.status(), StatusCode::SERVICE_UNAVAILABLE);

    let drain_bytes = axum::body::to_bytes(res_draining.into_body(), 4096)
        .await
        .unwrap();
    let drain_json: Value = serde_json::from_slice(&drain_bytes).unwrap();
    assert_eq!(drain_json["reason"], "draining");
}

#[tokio::test]
async fn metrics_endpoint_returns_openmetrics_text_content_type() {
    // Arrange
    let (_, _, state) = build_probes_harness();
    let app = metrics_router().with_state(state);

    // Act
    let res = get_probe(&app, "/metrics").await;

    // Assert
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/plain; version=0.0.4; charset=utf-8"
    );
}

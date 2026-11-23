use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use metrics_exporter_prometheus::PrometheusBuilder;
use serde_json::Value;
use tower::ServiceExt as _;

use chat_common::clock::{Clock, SystemClock};
use chat_common::config::{RuntimeConfig, RuntimeConfigStore, SfuConfig};
use chat_common::error::AppError;
use chat_sfu_node::metrics::{METRIC_SFU_ACTIVE_PARTICIPANTS, METRIC_SFU_ACTIVE_ROOMS};
use chat_sfu_node::{SfuMediaBackend, SfuRoomSpec, SfuRouterBackend};

use crate::modules::calls::CallJoinTokenSigner;

use super::{
    ProbesState, PrometheusMetricsRenderer, ReadinessProbe, RouterSfuProbe, SfuProbe,
    metrics_router, public_probes_router,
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

#[derive(Debug)]
struct MockSfuProbe {
    healthy: AtomicBool,
    refreshes: AtomicUsize,
}

#[async_trait]
impl SfuProbe for MockSfuProbe {
    async fn check_sfu_health(&self) -> Result<bool, AppError> {
        Ok(self.healthy.load(Ordering::Acquire))
    }

    fn refresh_sfu_metrics(&self) {
        self.refreshes.fetch_add(1, Ordering::AcqRel);
        metrics::gauge!(METRIC_SFU_ACTIVE_ROOMS).set(2.0);
        metrics::gauge!(METRIC_SFU_ACTIVE_PARTICIPANTS).set(5.0);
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
async fn readyz_checks_sfu_health_only_when_enabled() {
    // Arrange
    let (_, _, base_state) = build_probes_harness();
    let mock_sfu = Arc::new(MockSfuProbe {
        healthy: AtomicBool::new(false),
        refreshes: AtomicUsize::new(0),
    });

    // Disabled SFU ignores unhealthy SFU probe -> 200 OK
    let disabled_app = public_probes_router()
        .with_state(base_state.clone().with_sfu(false, Some(mock_sfu.clone())));
    assert_eq!(
        get_probe(&disabled_app, "/readyz").await.status(),
        StatusCode::OK
    );

    // Enabled SFU fails readiness -> 503 reason=sfu_unavailable
    let enabled_app =
        public_probes_router().with_state(base_state.with_sfu(true, Some(mock_sfu.clone())));
    let res_unhealthy = get_probe(&enabled_app, "/readyz").await;
    assert_eq!(res_unhealthy.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body_bytes = axum::body::to_bytes(res_unhealthy.into_body(), 4096)
        .await
        .unwrap();
    let body_json: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(body_json["reason"], "sfu_unavailable");

    // Healthy SFU restores 200 OK
    mock_sfu.healthy.store(true, Ordering::Release);
    assert_eq!(
        get_probe(&enabled_app, "/readyz").await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn metrics_endpoint_returns_openmetrics_text_content_type_and_refreshes_sfu_gauges() {
    // Arrange
    let store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
    let db_probe = Arc::new(MockDbProbe {
        healthy: AtomicBool::new(true),
    });
    let sfu_cfg = SfuConfig {
        enabled: true,
        udp_port_min: 0,
        udp_port_max: 0,
        ..SfuConfig::default()
    };
    let verifier = CallJoinTokenSigner::from_seed([7_u8; 32], "chat-gateway", "chat-sfu")
        .to_verifier()
        .unwrap();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let sfu_backend =
        Arc::new(SfuRouterBackend::from_sfu_config(&sfu_cfg, verifier, clock).unwrap());
    sfu_backend
        .allocate_room(SfuRoomSpec {
            room_id: "probe-room-1".to_owned(),
            conversation_id: uuid::Uuid::now_v7(),
            max_participants: 8,
            created_at_unix_secs: 1_760_000_000,
        })
        .await
        .unwrap();

    let sfu_probe = Arc::new(MockSfuProbe {
        healthy: AtomicBool::new(true),
        refreshes: AtomicUsize::new(0),
    });
    let router_probe = RouterSfuProbe::new(sfu_backend);
    assert!(router_probe.check_sfu_health().await.unwrap());

    let recorder = PrometheusBuilder::new().build_recorder();
    let renderer = Arc::new(PrometheusMetricsRenderer::new(recorder.handle()));
    let state = ProbesState::new(store, db_probe, renderer).with_sfu(true, Some(sfu_probe.clone()));
    let app = metrics_router().with_state(state);

    // Act
    let res = get_probe(&app, "/metrics").await;

    // Assert
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/plain; version=0.0.4; charset=utf-8"
    );
    assert_eq!(sfu_probe.refreshes.load(Ordering::Acquire), 1);
}

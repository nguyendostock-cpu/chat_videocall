use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{TimeZone, Utc};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt as _;

use chat_common::clock::FixedClock;
use chat_common::error::AppError;

use crate::modules::probes::{ProbesState, ReadinessProbe};
use crate::state::{AppState, GatewayConfig};

use super::{build_http_router, build_metrics_router};

#[derive(Debug)]
struct AlwaysHealthyProbe;

#[async_trait::async_trait]
impl ReadinessProbe for AlwaysHealthyProbe {
    async fn check_database(&self) -> Result<(), AppError> {
        Ok(())
    }
}

async fn make_unit_app_state() -> AppState {
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://chat_app:pass@127.0.0.1:15432/chat_videocall")
        .expect("lazy pool");
    let cfg = GatewayConfig::for_testing(
        "postgres://chat_app:pass@127.0.0.1:15432/chat_videocall",
        PathBuf::from("./target/test-media-app"),
    );
    let clock = Arc::new(FixedClock::new(
        Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap(),
    ));
    let mut state = AppState::build_with_clock(pool, &cfg, clock, false)
        .await
        .expect("build state");
    state.probes = ProbesState::new(
        Arc::clone(&state.config_store),
        Arc::new(AlwaysHealthyProbe),
        Arc::clone(&state.probes.metrics_renderer),
    );
    state
}

#[tokio::test]
async fn public_router_serves_healthz_readyz_and_auth_config_but_hides_metrics() {
    // Arrange
    let state = make_unit_app_state().await;
    let public_app = build_http_router(state.clone());
    let metrics_app = build_metrics_router(state);

    // Act
    let health_resp = public_app
        .clone()
        .oneshot(Request::get("/healthz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let ready_resp = public_app
        .clone()
        .oneshot(Request::get("/readyz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let auth_cfg_resp = public_app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/config")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let leaked_metrics_resp = public_app
        .oneshot(Request::get("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let internal_metrics_resp = metrics_app
        .oneshot(Request::get("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();

    // Assert
    assert_eq!(health_resp.status(), StatusCode::OK);
    assert!(health_resp.headers().contains_key("x-request-id"));
    assert_eq!(ready_resp.status(), StatusCode::OK);
    assert_eq!(auth_cfg_resp.status(), StatusCode::OK);
    assert_eq!(leaked_metrics_resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(internal_metrics_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn readyz_flips_to_503_immediately_when_ws_hub_initiates_drain() {
    // Arrange
    let state = make_unit_app_state().await;
    let public_app = build_http_router(state.clone());

    // Act
    let _report = state
        .ws_hub
        .initiate_drain("SIGTERM", 1_000, 15_000, 25_000);
    let ready_resp = public_app
        .oneshot(Request::get("/readyz").body(Body::empty()).unwrap())
        .await
        .unwrap();

    // Assert
    assert_eq!(ready_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn protected_v1_route_rejects_missing_bearer_token_with_401() {
    // Arrange
    let state = make_unit_app_state().await;
    let public_app = build_http_router(state);

    // Act
    let resp = public_app
        .oneshot(
            Request::get("/api/v1/users/me")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn phase2_protected_routes_are_mounted_and_require_jwt() {
    // Arrange
    let state = make_unit_app_state().await;
    let public_app = build_http_router(state);

    // Act
    let ice_resp = public_app
        .clone()
        .oneshot(
            Request::get("/api/v1/calls/ice-servers")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let report_resp = public_app
        .clone()
        .oneshot(
            Request::post("/api/v1/reports")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    let delete_resp = public_app
        .oneshot(
            Request::delete("/api/v1/users/me")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();

    // Assert: mounted (401 Unauthorized, never 404/405)
    assert_eq!(ice_resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(report_resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(delete_resp.status(), StatusCode::UNAUTHORIZED);
}

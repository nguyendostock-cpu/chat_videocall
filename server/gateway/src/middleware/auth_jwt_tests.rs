use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::middleware;
use axum::routing::get;
use chrono::{TimeZone, Utc};
use serde_json::Value;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::error::ErrorCode;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};

use super::{AuthJwtState, AuthPrincipal, auth_jwt_middleware};
use crate::ws::session::MokaSessionRevocationCache;

fn test_jwt_state() -> AuthJwtState {
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let clock = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [11_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let cache = Arc::new(MokaSessionRevocationCache::default());
    AuthJwtState::new(codec, cache, clock)
}

async fn protected_handler(principal: AuthPrincipal) -> String {
    format!("{}:{}", principal.user_id, principal.device_id)
}

#[tokio::test]
async fn revoked_session_blocks_http_rest_immediately_with_401_session_revoked() {
    // Arrange
    let jwt_state = test_jwt_state();
    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let token = jwt_state
        .jwt_codec
        .issue_access_token(
            user_id,
            device_id,
            1,
            jwt_state.clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap();

    let app = Router::new()
        .route("/api/v1/protected", get(protected_handler))
        .layer(middleware::from_fn_with_state(
            jwt_state.clone(),
            auth_jwt_middleware,
        ))
        .with_state(jwt_state.clone());

    // Act 1: before revocation -> 200 OK
    let req_ok = Request::builder()
        .uri("/api/v1/protected")
        .header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
        .body(Body::empty())
        .unwrap();
    let response_ok = app.clone().oneshot(req_ok).await.unwrap();
    assert_eq!(response_ok.status(), StatusCode::OK);

    // Act 2: mark device session revoked -> 0ms blind window on HTTP REST
    jwt_state.mark_revoked(device_id, 1);
    let req_revoked = Request::builder()
        .uri("/api/v1/protected")
        .header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
        .header("x-request-id", "req-revoke-check")
        .body(Body::empty())
        .unwrap();
    let response_revoked = app.oneshot(req_revoked).await.unwrap();

    // Assert
    assert_eq!(response_revoked.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response_revoked.headers().get("x-request-id").unwrap(),
        "req-revoke-check"
    );
    let body_bytes = axum::body::to_bytes(response_revoked.into_body(), 16 * 1024)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(json["error_code"], ErrorCode::SessionRevoked.as_str());
    assert_eq!(json["request_id"], "req-revoke-check");
}

#[tokio::test]
async fn auth_extractor_works_directly_without_layer_and_rejects_expired_jwt() {
    // Arrange
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let clock = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [12_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let jwt_state = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    );
    let token = jwt_state
        .jwt_codec
        .issue_access_token(
            Uuid::now_v7(),
            Uuid::now_v7(),
            1,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap();
    let app = Router::new()
        .route("/api/v1/direct", get(protected_handler))
        .with_state(jwt_state);

    // Act: advance clock past 15-minute TTL
    clock.advance_secs(901);
    let req = Request::builder()
        .uri("/api/v1/direct")
        .header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();

    // Assert
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["error_code"], "UNAUTHENTICATED");
}

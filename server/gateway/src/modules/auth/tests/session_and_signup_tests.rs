//! Unit tests for signup policy, refresh token reuse detection, and Argon2 semaphore saturation.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, MessageBroker as _};

use crate::audit::AuditAction;

use super::fixtures::{build_test_harness, post_json};

#[tokio::test]
async fn register_enforces_allow_public_signup_and_password_length() {
    // Arrange
    let h = build_test_harness(false);

    // Act 1: config reflects allow_public_signup = false
    let cfg_res = h
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/config")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cfg_res.status(), StatusCode::OK);

    // Act 2: signup without invite when ALLOW_PUBLIC_SIGNUP=false -> 403 FORBIDDEN
    let (st_no_inv, _) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "alice_1", "email": "alice@example.com",
            "password": "VeryStrongPassword123!", "display_name": "Alice",
            "device_name": "Desktop", "platform": "LINUX", "app_version": "0.1.0"
        }),
    )
    .await;
    assert_eq!(st_no_inv, StatusCode::FORBIDDEN);

    // Act 3: short password (< 10 chars) -> 400 INVALID_INPUT
    let (st_short, _) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "alice_1", "email": "alice@example.com", "password": "short",
            "display_name": "Alice", "device_name": "Desktop", "platform": "LINUX",
            "app_version": "0.1.0", "invite_code": "INVITE-1"
        }),
    )
    .await;
    assert_eq!(st_short, StatusCode::BAD_REQUEST);

    // Act 4: valid invite + strong password -> 201 CREATED
    h.repo
        .valid_invites
        .lock()
        .unwrap()
        .push("INVITE-1".to_owned());
    let (st_ok, _) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "alice_1", "email": "alice@example.com",
            "password": "VeryStrongPassword123!", "display_name": "Alice",
            "device_name": "Desktop", "platform": "LINUX", "app_version": "0.1.0",
            "invite_code": "INVITE-1"
        }),
    )
    .await;

    // Assert
    assert_eq!(st_ok, StatusCode::CREATED);
}

#[tokio::test]
async fn refresh_rotation_detects_token_reuse_and_revokes_device_with_401_compromised() {
    // Arrange
    let h = build_test_harness(true);
    let mut sub = h
        .broker
        .subscribe(BrokerTopic::SessionRevocations)
        .await
        .unwrap();
    let (reg_st, reg_json) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "bob_rot", "email": "bob@example.com",
            "password": "StrongPassword!2026", "display_name": "Bob",
            "device_name": "Phone", "platform": "ANDROID", "app_version": "0.1.0"
        }),
    )
    .await;
    assert_eq!(reg_st, StatusCode::CREATED);
    let device_id = Uuid::parse_str(reg_json["device_id"].as_str().unwrap()).unwrap();
    let refresh_1 = reg_json["refresh_token"].as_str().unwrap().to_owned();

    // Act 1: Legitimate refresh rotates token
    let (refresh_st, rotated_json) = post_json(
        &h.app,
        "/api/v1/auth/refresh",
        None,
        &json!({ "device_id": device_id, "refresh_token": refresh_1 }),
    )
    .await;
    assert_eq!(refresh_st, StatusCode::OK);
    assert_ne!(refresh_1, rotated_json["refresh_token"].as_str().unwrap());

    // Act 2: Replay stale refresh_1 -> 401 SESSION_COMPROMISED + ForceLogout + Audit
    let (reuse_st, reuse_json) = post_json(
        &h.app,
        "/api/v1/auth/refresh",
        None,
        &json!({ "device_id": device_id, "refresh_token": refresh_1 }),
    )
    .await;

    // Assert
    assert_eq!(reuse_st, StatusCode::UNAUTHORIZED);
    assert_eq!(reuse_json["error_code"], "SESSION_COMPROMISED");
    assert!(h.jwt.is_revoked(device_id, 1));
    assert!(matches!(
        sub.recv().await.unwrap().event,
        BrokerEvent::SessionRevoked(sig) if sig.device_id == device_id && sig.reason == "TOKEN_REUSE"
    ));
    assert!(
        h.audit_sink
            .snapshot()
            .iter()
            .any(|e| e.action == AuditAction::TokenReuseDetected)
    );
}

#[tokio::test]
async fn argon2_semaphore_limits_concurrency_and_fails_fast_when_saturated() {
    // Arrange
    let h = build_test_harness(true);
    let _p1 = h.sem.clone().try_acquire_owned().unwrap();
    let _p2 = h.sem.clone().try_acquire_owned().unwrap();

    // Act: 3rd Argon2id task while 2 permits are held -> 503 SERVICE_UNAVAILABLE immediately
    let (status, json) = post_json(
        &h.app,
        "/api/v1/auth/register",
        None,
        &json!({
            "username": "overload_user", "email": "overload@example.com",
            "password": "StrongPassword!2026", "display_name": "Overload",
            "device_name": "Desktop", "platform": "WINDOWS", "app_version": "0.1.0"
        }),
    )
    .await;

    // Assert
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json["error_code"], "SERVICE_UNAVAILABLE");
}

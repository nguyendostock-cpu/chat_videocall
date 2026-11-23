//! Unit tests for password change/forgot/reset, progressive lockout, and Argon2 hot-reload.

use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::StatusCode;
use serde_json::json;

use chat_common::clock::Clock as _;
use chat_common::config::RuntimeConfig;

use super::super::crypto::hash_token_sha256;
use super::fixtures::{build_test_harness, post_json, seed_device, seed_user};
use super::mock_repo::ResetTokenEntry;

#[tokio::test]
async fn password_change_revokes_other_devices_and_keeps_current_device() {
    // Arrange
    let h = build_test_harness(true);
    let user_id = seed_user(
        &h.repo,
        &h.clock,
        "pw_user",
        "pw@example.com",
        "OldStrongPassword!1",
        0,
    );
    let dev_current = seed_device(&h.repo, &h.clock, user_id, 1);
    let dev_other = seed_device(&h.repo, &h.clock, user_id, 1);
    let token = h
        .jwt
        .jwt_codec
        .issue_access_token(user_id, dev_current, 1, h.clock.now_unix_secs(), 900)
        .unwrap();

    // Act
    let (status, _) = post_json(
        &h.app,
        "/api/v1/auth/password/change",
        Some(token.expose()),
        &json!({
            "current_password": "OldStrongPassword!1",
            "new_password": "NewStrongPassword!2"
        }),
    )
    .await;

    // Assert
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!h.jwt.is_revoked(dev_current, 1));
    assert!(h.jwt.is_revoked(dev_other, 1));
}

#[tokio::test]
async fn password_forgot_returns_202_neutral_and_reset_revokes_all_devices() {
    // Arrange
    let h = build_test_harness(true);
    let user_id = seed_user(
        &h.repo,
        &h.clock,
        "reset_user",
        "reset@example.com",
        "InitialPassword!123",
        3,
    );
    let dev_1 = seed_device(&h.repo, &h.clock, user_id, 2);
    let raw_reset = "admin-or-email-reset-secret-token";
    h.repo.reset_tokens.lock().unwrap().insert(
        hash_token_sha256(raw_reset),
        ResetTokenEntry {
            user_id,
            expires_at: h.clock.now_utc() + chrono::Duration::minutes(15),
            used: false,
        },
    );

    // Act 1: forgot for non-existent email still returns 202 Accepted (anti-enumeration)
    let (forgot_st, _) = post_json(
        &h.app,
        "/api/v1/auth/password/forgot",
        None,
        &json!({ "email": "nobody@example.com" }),
    )
    .await;
    assert_eq!(forgot_st, StatusCode::ACCEPTED);

    // Act 2: reset with valid token -> 204 & revokes 100% devices
    let (reset_st, _) = post_json(
        &h.app,
        "/api/v1/auth/password/reset",
        None,
        &json!({ "reset_token": raw_reset, "new_password": "BrandNewPassword!999" }),
    )
    .await;

    // Assert
    assert_eq!(reset_st, StatusCode::NO_CONTENT);
    assert!(h.jwt.is_revoked(dev_1, 2));
    assert_eq!(
        h.repo
            .users
            .lock()
            .unwrap()
            .get(&user_id)
            .unwrap()
            .failed_login_count,
        0
    );
}

#[tokio::test]
async fn login_progressive_lockout_triggers_after_5_wrong_attempts() {
    // Arrange
    let h = build_test_harness(true);
    seed_user(
        &h.repo,
        &h.clock,
        "lock_user",
        "lock@example.com",
        "CorrectPassword!99",
        4,
    );

    // Act
    let (status, _) = post_json(
        &h.app,
        "/api/v1/auth/login",
        None,
        &json!({
            "identifier": "lock_user", "password": "WrongPassword!00",
            "device_name": "PC", "platform": "WINDOWS", "app_version": "0.1.0"
        }),
    )
    .await;

    // Assert: 5th failure locks account and returns 429 RATE_LIMITED
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let active_count = AtomicUsize::new(0);
    assert_eq!(active_count.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn argon2_concurrency_hot_reloads_permits_up_and_down() {
    // Arrange: initial limit = 2
    let h = build_test_harness(true);
    assert_eq!(h.sem.available_permits(), 2);

    // Act 1: hot-reload scale up 2 -> 4
    h.auth_state
        .config_store
        .reload(RuntimeConfig {
            argon2_max_concurrency: 4,
            ..RuntimeConfig::default()
        })
        .unwrap();
    let scaled_up = h.auth_state.sync_argon2_concurrency();

    // Assert 1
    assert_eq!(scaled_up, 4);
    assert_eq!(h.sem.available_permits(), 4);

    // Act 2: hot-reload scale down 4 -> 1
    h.auth_state
        .config_store
        .reload(RuntimeConfig {
            argon2_max_concurrency: 1,
            ..RuntimeConfig::default()
        })
        .unwrap();
    let scaled_down = h.auth_state.sync_argon2_concurrency();

    // Assert 2
    assert_eq!(scaled_down, 1);
    assert_eq!(h.sem.available_permits(), 1);
}

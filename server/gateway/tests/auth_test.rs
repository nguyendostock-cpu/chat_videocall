//! Live PG18 integration tests for Auth, Ed25519 JWT, refresh rotation/reuse, device revocation,
//! logout & startup `hydrate_from_db` (`WP-09`, `MED-W25-03`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::sync::Arc;

use serde_json::{Value, json};

use chat_common::clock::SystemClock;
use chat_gateway::middleware::AuthJwtState;
use chat_gateway::ws::MokaSessionRevocationCache;

use common::{TestGateway, TestUser, spawn_test_gateway};

async fn login_device(
    gw: &TestGateway,
    identifier: &str,
    pw: &str,
    name: &str,
    plat: &str,
) -> Value {
    let resp = gw
        .http
        .post(format!("{}/api/v1/auth/login", gw.base_url))
        .json(&json!({
            "identifier": identifier,
            "password": pw,
            "device_id": null,
            "device_name": name,
            "platform": plat,
            "app_version": "0.1.0-test"
        }))
        .send()
        .await
        .expect("POST /auth/login");
    assert_eq!(resp.status(), 200);
    resp.json().await.expect("parse login")
}

async fn assert_users_me_status(gw: &TestGateway, token: &str, expected: u16) -> Value {
    let resp = gw
        .http
        .get(format!("{}/api/v1/users/me", gw.base_url))
        .header("authorization", TestGateway::bearer(token))
        .send()
        .await
        .expect("GET /users/me");
    assert_eq!(resp.status(), expected);
    resp.json().await.expect("parse /users/me")
}

async fn verify_refresh_rotation_and_reuse(gw: &TestGateway, user: &TestUser) {
    let dev2 = login_device(gw, &user.username, &user.password, "Laptop 2", "WINDOWS").await;
    let dev2_id = dev2["device_id"].as_str().unwrap();
    let dev2_jwt = dev2["access_token"].as_str().unwrap();
    let dev2_rt1 = dev2["refresh_token"].as_str().unwrap();

    let rotated: Value = gw
        .http
        .post(format!("{}/api/v1/auth/refresh", gw.base_url))
        .json(&json!({ "refresh_token": dev2_rt1, "device_id": dev2_id }))
        .send()
        .await
        .expect("POST /auth/refresh")
        .json()
        .await
        .unwrap();
    assert_ne!(rotated["refresh_token"].as_str().unwrap(), dev2_rt1);

    let reuse = gw
        .http
        .post(format!("{}/api/v1/auth/refresh", gw.base_url))
        .json(&json!({ "refresh_token": dev2_rt1, "device_id": dev2_id }))
        .send()
        .await
        .expect("POST /auth/refresh reuse");
    assert_eq!(reuse.status(), 401);
    let err: Value = reuse.json().await.unwrap();
    assert_eq!(err["error_code"], json!("SESSION_COMPROMISED"));

    let blocked = assert_users_me_status(gw, dev2_jwt, 401).await;
    assert_eq!(blocked["error_code"], json!("SESSION_REVOKED"));
}

async fn verify_device_revoke_and_hydration(gw: &TestGateway, user: &TestUser) {
    let dev3 = login_device(gw, &user.email, &user.password, "Phone 3", "ANDROID").await;
    let dev3_id = dev3["device_id"].as_str().unwrap();
    let dev3_jwt = dev3["access_token"].as_str().unwrap();

    let del = gw
        .http
        .delete(format!("{}/api/v1/devices/{dev3_id}", gw.base_url))
        .header("authorization", TestGateway::bearer(&user.access_token))
        .send()
        .await
        .expect("DELETE /devices/{id}");
    assert_eq!(del.status(), 204);
    let _ = assert_users_me_status(gw, dev3_jwt, 401).await;

    let fresh_jwt = AuthJwtState::new(
        Arc::clone(&gw.running.state.jwt.jwt_codec),
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::new(SystemClock),
    );
    let hydrated = fresh_jwt
        .hydrate_from_db(&gw.running.state.pool)
        .await
        .expect("hydrate_from_db");
    assert!(hydrated >= 2);
    assert!(fresh_jwt.authenticate_token(dev3_jwt).is_err());
}

#[tokio::test]
async fn auth_register_login_refresh_reuse_revoke_and_hydrate_live_pg() {
    // Arrange
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };

    // Act 1: Config + register + profile GET/PATCH
    let cfg: Value = gw
        .http
        .get(format!("{}/api/v1/auth/config", gw.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cfg["allow_public_signup"], json!(true));
    assert_eq!(cfg["max_attachment_bytes"], json!(26_214_400));

    let user = gw.register_user("auth").await;
    let me = assert_users_me_status(&gw, &user.access_token, 200).await;
    assert_eq!(me["username"], json!(user.username));
    let patch = gw
        .http
        .patch(format!("{}/api/v1/users/me", gw.base_url))
        .header("authorization", TestGateway::bearer(&user.access_token))
        .json(&json!({ "display_name": "Updated Auth User" }))
        .send()
        .await
        .unwrap();
    assert_eq!(patch.status(), 200);

    // Act 2..3: Refresh rotation/reuse + device revoke + DB hydration
    verify_refresh_rotation_and_reuse(&gw, &user).await;
    verify_device_revoke_and_hydration(&gw, &user).await;

    // Act 4: Logout device 1 -> immediate 401 SESSION_REVOKED
    let logout = gw
        .http
        .post(format!("{}/api/v1/auth/logout", gw.base_url))
        .header("authorization", TestGateway::bearer(&user.access_token))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), 204);
    let _ = assert_users_me_status(&gw, &user.access_token, 401).await;

    gw.shutdown().await;
}

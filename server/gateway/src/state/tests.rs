use std::path::PathBuf;
use std::sync::Arc;

use chrono::{TimeZone, Utc};
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::security::ACCESS_TOKEN_TTL_SECS;

use super::{AppState, GatewayConfig};

#[tokio::test]
async fn app_state_shares_single_revocation_cache_across_all_consumers() {
    // Arrange: build lazy PgPool (no network I/O) and AppState without DB hydration.
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://chat_app:pass@127.0.0.1:15432/chat_videocall")
        .expect("lazy pool");
    let cfg = GatewayConfig::for_testing(
        "postgres://chat_app:pass@127.0.0.1:15432/chat_videocall",
        PathBuf::from("./target/test-media-state"),
    );
    let clock = Arc::new(FixedClock::new(
        Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap(),
    ));

    // Act
    let state = AppState::build_with_clock(
        pool,
        &cfg,
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        false,
    )
    .await
    .expect("build AppState");

    // Assert: MED-W25-03 exact Arc pointer equality across all HTTP/Auth/Devices/Admin consumers.
    assert!(Arc::ptr_eq(
        &state.jwt.revoked_sessions,
        &state.auth.jwt.revoked_sessions
    ));
    assert!(Arc::ptr_eq(
        &state.jwt.revoked_sessions,
        &state.devices.jwt.revoked_sessions
    ));
    assert!(Arc::ptr_eq(
        &state.jwt.revoked_sessions,
        &state.admin_socket.jwt.revoked_sessions
    ));

    // Marking revoked via AuthState immediately blocks HTTP middleware, DevicesState, AdminSocket & WS.
    let device_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();
    let token = state
        .jwt
        .jwt_codec
        .issue_access_token(
            user_id,
            device_id,
            2,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .expect("issue JWT");

    assert!(state.jwt.authenticate_token(token.expose()).is_ok());
    assert!(
        !state
            .ws_deps
            .revocation_checker
            .is_session_revoked(device_id, 2)
    );

    state.auth.jwt.mark_revoked(device_id, 2);

    assert!(state.jwt.authenticate_token(token.expose()).is_err());
    assert!(state.devices.jwt.is_revoked(device_id, 2));
    assert!(state.admin_socket.jwt.is_revoked(device_id, 2));
    assert!(
        state
            .ws_deps
            .revocation_checker
            .is_session_revoked(device_id, 2)
    );
}

#[tokio::test]
async fn app_state_wires_live_local_path_disk_usage_probe() {
    // Arrange
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://chat_app:pass@127.0.0.1:15432/chat_videocall")
        .expect("lazy pool");
    let cfg = GatewayConfig::for_testing(
        "postgres://chat_app:pass@127.0.0.1:15432/chat_videocall",
        PathBuf::from("./target/test-media-disk-probe"),
    );
    let clock = Arc::new(FixedClock::new(
        Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap(),
    ));

    // Act
    let state = AppState::build_with_clock(
        pool,
        &cfg,
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        false,
    )
    .await
    .expect("build AppState");
    let disk_pct = state
        .media
        .disk_probe
        .media_disk_usage_pct()
        .expect("live disk usage probe");

    // Assert: HRK-G3-03 real LocalPathDiskUsageProbe returns live > 0.0% utilization
    assert!(disk_pct > 0.0 && disk_pct <= 100.0);
}

#[test]
fn gateway_config_debug_redacts_secrets_and_builds_ed25519_codec() {
    // Arrange
    let cfg = GatewayConfig::for_testing(
        "postgres://chat_app:super_secret_pw@127.0.0.1:15432/chat_videocall",
        PathBuf::from("./target/test-media-cfg"),
    );

    // Act
    let debug_str = format!("{cfg:?}");
    let codec = cfg.build_jwt_codec().expect("build codec");
    let token = codec
        .issue_access_token(Uuid::now_v7(), Uuid::now_v7(), 1, 1_763_769_600, 900)
        .expect("sign");

    // Assert
    assert!(!debug_str.contains("super_secret_pw"));
    assert!(debug_str.contains("[REDACTED]"));
    assert!(
        codec
            .verify_access_token(token.expose(), 1_763_769_610)
            .is_ok()
    );
}

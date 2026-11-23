use std::collections::HashMap;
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
async fn app_state_wires_phase2_account_deletion_calls_reports_and_signaling() {
    // Arrange
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://chat_app:pass@127.0.0.1:15432/chat_videocall")
        .expect("lazy pool");
    let cfg = GatewayConfig::for_testing(
        "postgres://chat_app:pass@127.0.0.1:15432/chat_videocall",
        PathBuf::from("./target/test-media-phase2"),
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

    // Assert: shared argon2 semaphore & revocation cache on UsersState::with_account_deletion
    let deletion_deps = state
        .users
        .account_deletion
        .as_ref()
        .expect("UsersState::with_account_deletion wired");
    assert!(Arc::ptr_eq(
        &state.jwt.revoked_sessions,
        &deletion_deps.jwt.revoked_sessions
    ));
    assert!(Arc::ptr_eq(
        &state.auth.argon2_semaphore,
        &deletion_deps.argon2_semaphore
    ));
    assert!(Arc::ptr_eq(&state.rate_limiter, &state.calls.rate_limiter));
    assert!(Arc::ptr_eq(
        &state.rate_limiter,
        &state.reports.rate_limiter
    ));
    assert_eq!(state.call_signaling.active_call_count(), 0);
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

#[test]
fn gateway_config_from_lookup_loads_phase2_turn_push_and_runtime() {
    // Arrange
    let env: HashMap<String, String> = [
        (
            "DATABASE_URL",
            "postgres://chat_app:db_secret_pw@127.0.0.1:5432/chat_videocall",
        ),
        ("MAX_CALLS_PER_MIN", "15"),
        ("TURN_SHARED_SECRET", "turn_hmac_secret_value"),
        ("TURN_DOMAIN", "turn.chat.example"),
        ("TURN_REALM", "chat.example"),
        ("TURN_TTL_SECS", "50000"),
        ("TURN_MAX_BPS", "2500000"),
        ("APNS_VOIP_TOPIC", "com.chat.app.voip"),
        ("APNS_USE_SANDBOX", "1"),
        ("FCM_PROJECT_ID", "chat-project"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let lookup = |k: &str| env.get(k).cloned();

    // Act
    let cfg = GatewayConfig::from_lookup(&lookup).expect("load gateway config");

    // Assert
    assert_eq!(cfg.runtime.max_calls_per_min, 15);
    assert_eq!(cfg.turn.domain, "turn.chat.example");
    assert_eq!(cfg.turn.realm, "chat.example");
    assert_eq!(cfg.turn.ttl_secs, 50_000);
    assert_eq!(cfg.turn.max_bps, 2_500_000);
    assert_eq!(
        cfg.turn.shared_secret.as_ref().map(|s| s.expose().as_str()),
        Some("turn_hmac_secret_value")
    );
    assert_eq!(
        cfg.push.apns_voip_topic.as_deref(),
        Some("com.chat.app.voip")
    );
    assert!(cfg.push.apns_use_sandbox);
    assert_eq!(cfg.push.fcm_project_id.as_deref(), Some("chat-project"));
}

#[test]
fn gateway_config_from_lookup_redacts_phase2_secrets_in_debug() {
    // Arrange
    let env: HashMap<String, String> = [
        (
            "DATABASE_URL",
            "postgres://chat_app:db_secret_pw@127.0.0.1:5432/chat_videocall",
        ),
        ("TURN_SHARED_SECRET", "turn_hmac_secret_value"),
        ("APNS_PRIVATE_KEY_PEM", "PRIVATE_APNS_PEM_SECRET"),
        ("FCM_SERVICE_ACCOUNT_JSON", "{\"secret\":\"FCM_SA_SECRET\"}"),
        ("PUSH_AUTH_BEARER", "PUSH_BEARER_SECRET"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let lookup = |k: &str| env.get(k).cloned();

    // Act
    let cfg = GatewayConfig::from_lookup(&lookup).expect("load gateway config");
    let debug_str = format!("{cfg:?}");

    // Assert
    assert!(!debug_str.contains("db_secret_pw"));
    assert!(!debug_str.contains("turn_hmac_secret_value"));
    assert!(!debug_str.contains("PRIVATE_APNS_PEM_SECRET"));
    assert!(!debug_str.contains("FCM_SA_SECRET"));
    assert!(!debug_str.contains("PUSH_BEARER_SECRET"));
    assert!(debug_str.contains("[REDACTED]"));
}

#[test]
fn gateway_config_from_lookup_rejects_invalid_max_calls_per_min() {
    // Arrange
    let env: HashMap<String, String> = [
        (
            "DATABASE_URL",
            "postgres://chat_app:pw@127.0.0.1:5432/chat_videocall",
        ),
        ("MAX_CALLS_PER_MIN", "61"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let lookup = |k: &str| env.get(k).cloned();

    // Act
    let result = GatewayConfig::from_lookup(&lookup);

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn app_state_wires_sfu_backend_calls_signaling_probes_conversations_and_admin() {
    // Arrange
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://chat_app:pass@127.0.0.1:15432/chat_videocall")
        .expect("lazy pool");
    let mut cfg = GatewayConfig::for_testing(
        "postgres://chat_app:pass@127.0.0.1:15432/chat_videocall",
        PathBuf::from("./target/test-media-sfu-wiring"),
    );
    cfg.sfu.enabled = true;
    cfg.sfu.udp_port_min = 0;
    cfg.sfu.udp_port_max = 0;
    let clock = Arc::new(FixedClock::new(
        Utc.with_ymd_and_hms(2026, 11, 23, 12, 0, 0).unwrap(),
    ));

    // Act
    let state = AppState::build_with_clock(
        pool,
        &cfg,
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        false,
    )
    .await
    .expect("build AppState with SFU enabled");

    // Assert
    assert!(state.sfu_config.enabled);
    assert!(state.calls.sfu_config.enabled);
    assert!(state.calls.sfu_backend.is_some());
    assert!(state.calls.join_token_signer.is_some());
    assert!(state.conversations.sfu_kick_hook.is_some());
    assert!(state.probes.sfu_enabled);
    assert!(state.probes.sfu_probe.is_some());
    assert!(state.admin_socket.sfu_enabled);
    assert!(state.admin_socket.sfu_backend.is_some());

    let (st, _, stats_json) =
        crate::admin_socket::dispatch_admin_command("GET", "/admin/v1/stats", &state.admin_socket)
            .await;
    assert_eq!(st, 200);
    let parsed: serde_json::Value = serde_json::from_str(&stats_json).unwrap();
    assert_eq!(parsed["sfu_enabled"], serde_json::json!(true));
    assert_eq!(parsed["sfu_active_workers"], serde_json::json!(2));
}

use std::collections::HashMap;

use super::{
    DEFAULT_MAX_CALLS_PER_MIN, DEFAULT_TTL_DAYS, DEFAULT_TURN_DOMAIN, DEFAULT_TURN_MAX_BPS,
    DEFAULT_TURN_REALM, DEFAULT_TURN_TTL_SECS, MAX_TURN_TTL_SECS, MIN_TURN_TTL_SECS,
    PushDispatchConfig, RuntimeConfig, RuntimeConfigStore, TurnServerConfig,
};

fn env_lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).trim().to_owned()))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    move |key: &str| map.get(key).cloned()
}

#[test]
fn runtime_config_rejects_ttl_outside_7_to_30_days() {
    // Arrange
    let too_low = RuntimeConfig {
        server_ttl_days: 6,
        ..RuntimeConfig::default()
    };
    let too_high = RuntimeConfig {
        server_ttl_days: 31,
        ..RuntimeConfig::default()
    };

    // Act & Assert
    assert!(too_low.validate().is_err());
    assert!(too_high.validate().is_err());
}

#[test]
fn runtime_config_validates_max_calls_per_min_bounds_1_to_60() {
    // Arrange
    let default_cfg = RuntimeConfig::default();
    let min_valid = RuntimeConfig {
        max_calls_per_min: 1,
        ..RuntimeConfig::default()
    };
    let max_valid = RuntimeConfig {
        max_calls_per_min: 60,
        ..RuntimeConfig::default()
    };
    let zero_invalid = RuntimeConfig {
        max_calls_per_min: 0,
        ..RuntimeConfig::default()
    };
    let over_invalid = RuntimeConfig {
        max_calls_per_min: 61,
        ..RuntimeConfig::default()
    };

    // Act & Assert
    assert_eq!(default_cfg.max_calls_per_min, DEFAULT_MAX_CALLS_PER_MIN);
    assert!(default_cfg.validate().is_ok());
    assert!(min_valid.validate().is_ok());
    assert!(max_valid.validate().is_ok());
    assert!(zero_invalid.validate().is_err());
    assert!(over_invalid.validate().is_err());
}

#[test]
fn runtime_config_store_reloads_and_sets_draining_atomically() {
    // Arrange
    let store = RuntimeConfigStore::new(RuntimeConfig::default()).expect("default valid");
    assert_eq!(store.load().server_ttl_days, DEFAULT_TTL_DAYS);
    assert!(!store.load().allow_public_signup);

    // Act
    store
        .reload(RuntimeConfig {
            server_ttl_days: 30,
            allow_public_signup: true,
            max_calls_per_min: 12,
            ..RuntimeConfig::default()
        })
        .expect("reload must succeed");
    store.set_draining(true);

    // Assert
    let current = store.load();
    assert_eq!(current.server_ttl_days, 30);
    assert!(current.allow_public_signup);
    assert_eq!(current.max_calls_per_min, 12);
    assert!(current.is_draining);
}

#[test]
fn turn_server_config_uses_safe_defaults_and_rejects_invalid_ttl() {
    // Arrange
    let empty = env_lookup(&[]);
    let bad_ttl = env_lookup(&[("TURN_TTL_SECS", "not-a-number")]);

    // Act
    let defaults = TurnServerConfig::from_lookup(&empty).expect("defaults valid");
    let invalid = TurnServerConfig::from_lookup(&bad_ttl);

    // Assert
    assert!(defaults.shared_secret.is_none());
    assert_eq!(defaults.domain, DEFAULT_TURN_DOMAIN);
    assert_eq!(defaults.realm, DEFAULT_TURN_REALM);
    assert_eq!(defaults.ttl_secs, DEFAULT_TURN_TTL_SECS);
    assert_eq!(defaults.max_bps, DEFAULT_TURN_MAX_BPS);
    assert!(invalid.is_err());
}

#[test]
fn turn_server_config_loads_aliases_clamps_ttl_and_redacts_secret() {
    // Arrange
    let alias_low = env_lookup(&[
        ("TURN_AUTH_SECRET", "turn-alias-secret-xyz"),
        ("TURN_HOST", "turn-fallback.example.com"),
        ("TURN_REALM", "realm.example.com"),
        ("TURN_TTL_SECS", "120"),
        ("TURN_MAX_BPS", "1500000"),
    ]);
    let primary_high = env_lookup(&[
        ("TURN_SHARED_SECRET", "turn-primary-secret-abc"),
        ("TURN_AUTH_SECRET", "ignored-alias"),
        ("TURN_DOMAIN", "turn.example.com"),
        ("TURN_HOST", "ignored-host"),
        ("TURN_TTL_SECS", "999999"),
    ]);

    // Act
    let from_alias = TurnServerConfig::from_lookup(&alias_low).expect("alias valid");
    let from_primary = TurnServerConfig::from_lookup(&primary_high).expect("primary valid");
    let debug_str = format!("{from_primary:?}");

    // Assert
    assert_eq!(
        from_alias
            .shared_secret
            .as_ref()
            .map(|s| s.expose().as_str()),
        Some("turn-alias-secret-xyz")
    );
    assert_eq!(from_alias.domain, "turn-fallback.example.com");
    assert_eq!(from_alias.realm, "realm.example.com");
    assert_eq!(from_alias.ttl_secs, MIN_TURN_TTL_SECS);
    assert_eq!(from_alias.max_bps, 1_500_000);
    assert_eq!(
        from_primary
            .shared_secret
            .as_ref()
            .map(|s| s.expose().as_str()),
        Some("turn-primary-secret-abc")
    );
    assert_eq!(from_primary.domain, "turn.example.com");
    assert_eq!(from_primary.ttl_secs, MAX_TURN_TTL_SECS);
    assert!(!debug_str.contains("turn-primary-secret-abc"));
    assert!(debug_str.contains("[REDACTED]"));
}

#[test]
fn push_dispatch_config_loads_apns_and_fcm_fields() {
    // Arrange
    let lookup = env_lookup(&[
        ("APNS_PUSH_ENDPOINT", "https://api.sandbox.push.apple.com"),
        ("APNS_VOIP_TOPIC", "com.example.chat.voip"),
        ("APNS_KEY_ID", "KEY1234567"),
        ("APNS_TEAM_ID", "TEAM987654"),
        ("APNS_BUNDLE_ID", "com.example.chat"),
        ("APNS_USE_SANDBOX", "true"),
        (
            "FCM_PUSH_ENDPOINT",
            "https://fcm.googleapis.com/v1/projects/p/messages:send",
        ),
        ("FCM_PROJECT_ID", "chat-prod-123"),
    ]);

    // Act
    let cfg = PushDispatchConfig::from_lookup(&lookup);

    // Assert
    assert_eq!(
        cfg.apns_push_endpoint.as_deref(),
        Some("https://api.sandbox.push.apple.com")
    );
    assert_eq!(
        cfg.apns_voip_topic.as_deref(),
        Some("com.example.chat.voip")
    );
    assert_eq!(cfg.apns_key_id.as_deref(), Some("KEY1234567"));
    assert_eq!(cfg.apns_team_id.as_deref(), Some("TEAM987654"));
    assert_eq!(cfg.apns_bundle_id.as_deref(), Some("com.example.chat"));
    assert!(cfg.apns_use_sandbox);
    assert_eq!(
        cfg.fcm_push_endpoint.as_deref(),
        Some("https://fcm.googleapis.com/v1/projects/p/messages:send")
    );
    assert_eq!(cfg.fcm_project_id.as_deref(), Some("chat-prod-123"));
}

#[test]
fn push_dispatch_config_redacts_all_secrets_in_debug() {
    // Arrange
    let lookup = env_lookup(&[
        (
            "APNS_PRIVATE_KEY_PEM",
            "-----BEGIN PRIVATE KEY-----APNS_TOP_SECRET",
        ),
        (
            "FCM_SERVICE_ACCOUNT_JSON",
            "{\"private_key\":\"FCM_TOP_SECRET\"}",
        ),
        ("PUSH_AUTH_BEARER", "BEARER_TOP_SECRET_TOKEN"),
    ]);

    // Act
    let cfg = PushDispatchConfig::from_lookup(&lookup);
    let debug_str = format!("{cfg:?}");

    // Assert
    assert!(cfg.apns_private_key_pem.is_some());
    assert!(cfg.fcm_service_account_json.is_some());
    assert!(cfg.push_auth_bearer.is_some());
    assert!(!debug_str.contains("APNS_TOP_SECRET"));
    assert!(!debug_str.contains("FCM_TOP_SECRET"));
    assert!(!debug_str.contains("BEARER_TOP_SECRET_TOKEN"));
    assert_eq!(debug_str.matches("[REDACTED]").count(), 3);
}
